use crate::coalesce::coalesce_reads;
use crate::coop::{execute_coop_commit, read_ring_snapshot, RingSnapshot};
use crate::svd::{SvdDatabase, SvdRegister};
use mcu_engine::{
    decode_scalar_bytes, encode_scalar_bits, encode_scalar_bytes, now_unix_ms, AuditEntry,
    AuthorizationGrant, BoardIdentity, BreakpointInfo, CoreRegisters, DbgConfReport, DebugSnapshot,
    DisasmResponse, ErrorCode, EvidenceLevel, FailureStage, FlashEraseResult, FlashOptions,
    FlashPlan, FlashResult, GrantOperation, GrantStatus, IdentitySource, McuError, McuResult,
    MemoryDumpResponse, MemoryRegionKind, ProbeBackend, SampleBatch, SampleEntry, SampleQuality,
    SampleSource, ScalarType, SessionMachine, SessionState, StackFrame, TraceConfig, TraceEvent,
    TracePollResult, TraceStatus, TuneMode, TuneReceipt, TuneRequest, TuneStatus, VariableRef,
    WhitelistConfig, Writability,
};
use mcu_probe::{DecodedTracePacket, ItmDecoder, ProbeHandle};
use mcu_symbols::test_elf::DEMO_COOP_BUF_ADDR;
use mcu_symbols::SymbolIndex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionStatusSnapshot {
    pub session_id: String,
    pub state: SessionState,
    pub generation: u64,
    pub probe_serial: String,
    pub chip: String,
    pub artifact_build_id: String,
    pub elf_path: String,
    pub is_simulated: bool,
    pub halt_reason: Option<String>,
    pub identity_source: Option<IdentitySource>,
    pub raw_write_count: u64,
    pub halt_call_count: u64,
    pub dropped_frames: u64,
    pub history_evicted_frames: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchSummary {
    pub session_id: String,
    pub session_generation: u64,
    pub total_batches: usize,
    pub valid_batches: usize,
    pub last_quality: Option<SampleQuality>,
    pub last_board_tick: Option<u32>,
    pub latest_values: BTreeMap<String, f64>,
    pub min_values: BTreeMap<String, f64>,
    pub max_values: BTreeMap<String, f64>,
}

pub struct LiveSession {
    pub id: String,
    pub chip: String,
    pub probe_serial: String,
    pub is_simulated: bool,
    pub probe: ProbeHandle,
    pub symbols: Arc<SymbolIndex>, // Frozen at session open
    pub machine: SessionMachine,
    pub whitelist: WhitelistConfig,
    pub identity: Option<BoardIdentity>,
    pub receipts: HashMap<String, TuneReceipt>,
    pub history: Vec<SampleBatch>,
    pub seq_counter: u64,
    pub dropped_frames: u64,
    pub history_evicted_frames: u64,
    pub start_instant: Instant,
    pub coop_buf_addr: u64,
    pub breakpoints: BTreeSet<u64>,
    pub breakpoint_meta: BTreeMap<u64, BreakpointInfo>,
    pub trace_active: bool,
    pub trace_config: Option<TraceConfig>,
    pub trace_decoder: ItmDecoder,
    pub trace_events: VecDeque<TraceEvent>,
    pub trace_itm_console: String,
    pub trace_seq: u64,
    pub trace_total_bytes: u64,
    pub trace_dropped: u64,
    pub trace_overflows: u64,
}

pub struct StudioService {
    inner: Mutex<ServiceInner>,
    next_id: AtomicU64,
    audit_path: Option<PathBuf>,
    workspace_root: PathBuf,
}

struct ServiceInner {
    sessions: HashMap<String, LiveSession>,
    session_generations: HashMap<String, u64>,
    grants: HashMap<String, AuthorizationGrant>,
    flash_bindings: HashMap<String, String>, // probe_serial -> elf_sha256
}

impl StudioService {
    pub fn new(audit_path: Option<PathBuf>) -> Self {
        let ws = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::with_workspace_root(audit_path, ws)
    }

    pub fn with_workspace_root(audit_path: Option<PathBuf>, workspace_root: PathBuf) -> Self {
        let canon = workspace_root.canonicalize().unwrap_or(workspace_root);
        Self {
            inner: Mutex::new(ServiceInner {
                sessions: HashMap::new(),
                session_generations: HashMap::new(),
                grants: HashMap::new(),
                flash_bindings: HashMap::new(),
            }),
            next_id: AtomicU64::new(1),
            audit_path,
            workspace_root: canon,
        }
    }

    fn revoke_session_grants(grants: &mut HashMap<String, AuthorizationGrant>, session_id: &str) {
        let now = now_unix_ms();
        for g in grants.values_mut() {
            if g.session_id == session_id
                && matches!(g.status, GrantStatus::Pending | GrantStatus::Approved)
            {
                g.status = GrantStatus::Revoked;
                g.decided_at_ms = Some(now);
            }
        }
    }

    fn revoke_session_or_probe_grants(
        grants: &mut HashMap<String, AuthorizationGrant>,
        session_id: &str,
        probe_serial: &str,
    ) {
        let now = now_unix_ms();
        for g in grants.values_mut() {
            if (g.session_id == session_id || g.probe_serial == probe_serial)
                && matches!(g.status, GrantStatus::Pending | GrantStatus::Approved)
            {
                g.status = GrantStatus::Revoked;
                g.decided_at_ms = Some(now);
            }
        }
    }

    pub fn workspace_root(&self) -> &Path {
        &self.workspace_root
    }

    /// Canonicalizes both paths (resolving symlinks and Windows directory junctions)
    /// and rejects any path escaping `workspace_root`.
    pub fn check_path_in_workspace(workspace_root: &Path, candidate: &Path) -> McuResult<PathBuf> {
        let ws_canon = workspace_root.canonicalize().map_err(|e| {
            McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Workspace root unavailable: {e}"),
                false,
                "Verify workspace directory exists.",
            )
        })?;
        let target_canon = candidate.canonicalize().map_err(|_| {
            McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Path '{}' cannot be verified inside workspace root.", candidate.display()),
                false,
                "Provide an existing path inside the active workspace.",
            )
        })?;
        if target_canon.starts_with(&ws_canon) {
            Ok(target_canon)
        } else {
            Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Path '{}' is outside workspace root.", candidate.display()),
                false,
                "Only paths inside the active workspace are permitted.",
            ))
        }
    }

    fn append_audit(&self, entry: &AuditEntry) {
        let Some(ref path) = self.audit_path else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            if let Ok(line) = serde_json::to_string(entry) {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    fn gen_id(&self, prefix: &str) -> String {
        let n = self.next_id.fetch_add(1, Ordering::SeqCst);
        format!("{prefix}-{n}")
    }

    fn pick_session_id(inner: &ServiceInner, requested: Option<&str>) -> McuResult<String> {
        if let Some(id) = requested {
            if inner.sessions.contains_key(id) {
                return Ok(id.to_string());
            }
            return Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProbeConnect,
                format!("Session '{id}' not found"),
                false,
                "Check active sessions with `mcu live status`.",
            ));
        }
        match inner.sessions.len() {
            0 => Err(McuError::new(
                ErrorCode::NotFound,
                FailureStage::ProbeConnect,
                "No active live session.",
                false,
                "Open a session first with `mcu live open`.",
            )),
            1 => Ok(inner.sessions.keys().next().unwrap().clone()),
            _ => Err(McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::ProbeConnect,
                "Multiple active sessions exist; explicit session_id is required.",
                false,
                "Pass --session <id> (or session_id parameter).",
            )),
        }
    }

    pub async fn open_live_session(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        whitelist: WhitelistConfig,
        explicit_session_id: Option<String>,
    ) -> McuResult<SessionStatusSnapshot> {
        self.open_session_with_mode(backend, elf_path, chip, whitelist, explicit_session_id, false, false)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn open_session_with_mode(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        whitelist: WhitelistConfig,
        explicit_session_id: Option<String>,
        halt_on_connect: bool,
        reset_on_connect: bool,
    ) -> McuResult<SessionStatusSnapshot> {
        let bytes = std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::SymbolResolve, e))?;
        self.open_session_from_bytes_with_mode(
            backend,
            &bytes,
            elf_path.to_string_lossy().into_owned(),
            chip,
            whitelist,
            explicit_session_id,
            halt_on_connect,
            reset_on_connect,
        )
        .await
    }

    pub async fn open_live_session_from_bytes(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_bytes: &[u8],
        elf_path_label: String,
        chip: &str,
        whitelist: WhitelistConfig,
        explicit_session_id: Option<String>,
    ) -> McuResult<SessionStatusSnapshot> {
        self.open_session_from_bytes_with_mode(
            backend,
            elf_bytes,
            elf_path_label,
            chip,
            whitelist,
            explicit_session_id,
            false,
            false,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn open_session_from_bytes_with_mode(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_bytes: &[u8],
        elf_path_label: String,
        chip: &str,
        whitelist: WhitelistConfig,
        explicit_session_id: Option<String>,
        halt_on_connect: bool,
        reset_on_connect: bool,
    ) -> McuResult<SessionStatusSnapshot> {
        let build_id = format!("elf-{}", &mcu_symbols::elf::sha256_hex(elf_bytes)[..12]);
        let symbols = Arc::new(SymbolIndex::from_bytes(
            elf_bytes,
            elf_path_label.clone(),
            &build_id,
            whitelist.allow_cacheable_ram_write,
        )?);
        let probe_info = backend.probe_info();
        let probe = ProbeHandle::spawn(backend);

        if halt_on_connect {
            probe.connect_halted(chip, reset_on_connect).await?;
        } else {
            // Non-intrusive live attach (strictly NO halt/reset/unlock)
            probe.connect_live_no_halt(chip).await?;

            // Check core halt state
            if probe.is_core_halted().await? {
                probe.shutdown().await;
                return Err(McuError::new(
                    ErrorCode::HaltDetected,
                    FailureStage::ProbeConnect,
                    "Target core is halted; refusing to auto-resume.",
                    false,
                    "Inspect halt cause before opening live session.",
                ));
            }
        }

        // Verify board identity (embedded MCU_BUILD_ID takes precedence)
        let mut verified_identity: Option<BoardIdentity> = None;
        if let Some(ref id) = symbols.artifact.identity {
            let actual = probe.read_memory_bytes(id.address, id.expected_bytes.len()).await?;
            if actual != id.expected_bytes {
                probe.shutdown().await;
                return Err(McuError::new(
                    ErrorCode::FwMismatch,
                    FailureStage::IdentityVerify,
                    "Target MCU_BUILD_ID does not match ELF .live_id.",
                    false,
                    "Flash the matching firmware or load the exact ELF running on the board.",
                )
                .with_details(serde_json::json!({
                    "expected": id.expected_bytes,
                    "actual": actual,
                    "address": format!("0x{:08x}", id.address)
                })));
            }
            verified_identity = Some(id.clone());
        } else {
            let inner = self.inner.lock().await;
            if let Some(bound_sha) = inner.flash_bindings.get(&probe_info.serial) {
                if bound_sha == &symbols.artifact.elf_sha256 {
                    verified_identity = Some(BoardIdentity {
                        symbol: "<flash_verified>".into(),
                        address: 0,
                        expected_bytes: Vec::new(),
                        source: IdentitySource::FlashVerified,
                    });
                }
            }
        }

        let is_explicit_session = explicit_session_id.is_some();
        let session_id = explicit_session_id.unwrap_or_else(|| self.gen_id("sess"));
        let coop_buf_addr = symbols
            .elf_symbols
            .iter()
            .find(|(n, _)| n == "coop_buf")
            .map(|(_, a)| *a)
            .unwrap_or(DEMO_COOP_BUF_ADDR);

        let raw_write_count = probe.raw_write_count().await;
        let halt_call_count = probe.halt_call_count().await;

        let (snap, replaced_probes) = {
            let mut inner = self.inner.lock().await;
            let prev_gen = inner
                .session_generations
                .get(&session_id)
                .copied()
                .unwrap_or(0)
                .max(
                    inner
                        .sessions
                        .get(&session_id)
                        .map(|old| old.machine.generation())
                        .unwrap_or(0),
                );
            let mut machine = SessionMachine::with_initial_generation(prev_gen);
            machine.mark_identified();
            machine.enter_live_read_only()?;
            if verified_identity.is_some() && !whitelist.rules.is_empty() {
                machine.authorize_tune()?;
            }
            if halt_on_connect {
                machine.enter_halted_debug();
            }
            let new_gen = machine.generation();
            inner.session_generations.insert(session_id.clone(), new_gen);
            Self::revoke_session_grants(&mut inner.grants, &session_id);

            let snap = SessionStatusSnapshot {
                session_id: session_id.clone(),
                state: machine.state(),
                generation: new_gen,
                probe_serial: probe_info.serial.clone(),
                chip: chip.to_string(),
                artifact_build_id: symbols.artifact.build_id.clone(),
                elf_path: elf_path_label,
                is_simulated: probe_info.is_simulated,
                halt_reason: machine.halt_reason().map(|s| s.to_string()),
                identity_source: verified_identity.as_ref().map(|i| i.source),
                raw_write_count,
                halt_call_count,
                dropped_frames: 0,
                history_evicted_frames: 0,
            };

            let session = LiveSession {
                id: session_id.clone(),
                chip: chip.to_string(),
                probe_serial: probe_info.serial.clone(),
                is_simulated: probe_info.is_simulated,
                probe,
                symbols,
                machine,
                whitelist,
                identity: verified_identity,
                receipts: HashMap::new(),
                history: Vec::new(),
                seq_counter: 0,
                dropped_frames: 0,
                history_evicted_frames: 0,
                start_instant: Instant::now(),
                coop_buf_addr,
                breakpoints: BTreeSet::new(),
                breakpoint_meta: BTreeMap::new(),
                trace_active: false,
                trace_config: None,
                trace_decoder: ItmDecoder::new(),
                trace_events: VecDeque::new(),
                trace_itm_console: String::new(),
                trace_seq: 0,
                trace_total_bytes: 0,
                trace_dropped: 0,
                trace_overflows: 0,
            };

            let mut replaced_probes: Vec<ProbeHandle> = Vec::new();
            if !is_explicit_session {
                let stale_ids: Vec<String> = inner
                    .sessions
                    .iter()
                    .filter(|(id, s)| **id != session_id && s.probe_serial == probe_info.serial)
                    .map(|(id, _)| id.clone())
                    .collect();
                for sid in stale_ids {
                    if let Some(stale) = inner.sessions.remove(&sid) {
                        Self::revoke_session_grants(&mut inner.grants, &sid);
                        replaced_probes.push(stale.probe);
                    }
                }
            }
            if let Some(old) = inner.sessions.insert(session_id.clone(), session) {
                replaced_probes.push(old.probe);
            }
            (snap, replaced_probes)
        };
        for old_probe in replaced_probes {
            old_probe.shutdown().await;
        }
        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: "system".into(),
            action: "live.open".into(),
            session_id: Some(session_id),
            session_generation: Some(snap.generation),
            probe_serial: Some(snap.probe_serial.clone()),
            artifact_build_id: Some(snap.artifact_build_id.clone()),
            details: serde_json::json!({ "chip": chip }),
            outcome: "ok".into(),
        });
        Ok(snap)
    }

    pub async fn session_status(&self, session_id: Option<&str>) -> McuResult<SessionStatusSnapshot> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        Ok(SessionStatusSnapshot {
            session_id: s.id.clone(),
            state: s.machine.state(),
            generation: s.machine.generation(),
            probe_serial: s.probe_serial.clone(),
            chip: s.chip.clone(),
            artifact_build_id: s.symbols.artifact.build_id.clone(),
            elf_path: s.symbols.artifact.elf_path.clone(),
            is_simulated: s.is_simulated,
            halt_reason: s.machine.halt_reason().map(|h| h.to_string()),
            identity_source: s.identity.as_ref().map(|i| i.source),
            raw_write_count: s.probe.raw_write_count().await,
            halt_call_count: s.probe.halt_call_count().await,
            dropped_frames: s.dropped_frames,
            history_evicted_frames: s.history_evicted_frames,
        })
    }

    pub async fn list_sessions(&self) -> Vec<SessionStatusSnapshot> {
        let inner = self.inner.lock().await;
        let mut out = Vec::new();
        for s in inner.sessions.values() {
            out.push(SessionStatusSnapshot {
                session_id: s.id.clone(),
                state: s.machine.state(),
                generation: s.machine.generation(),
                probe_serial: s.probe_serial.clone(),
                chip: s.chip.clone(),
                artifact_build_id: s.symbols.artifact.build_id.clone(),
                elf_path: s.symbols.artifact.elf_path.clone(),
                is_simulated: s.is_simulated,
                halt_reason: s.machine.halt_reason().map(|h| h.to_string()),
                identity_source: s.identity.as_ref().map(|i| i.source),
                raw_write_count: s.probe.raw_write_count().await,
                halt_call_count: s.probe.halt_call_count().await,
                dropped_frames: s.dropped_frames,
                history_evicted_frames: s.history_evicted_frames,
            });
        }
        out
    }

    pub async fn close_session(&self, session_id: Option<&str>) -> McuResult<()> {
        let removed = {
            let mut inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let rem = inner.sessions.remove(&id);
            if let Some(ref s) = rem {
                let prev = inner.session_generations.get(&id).copied().unwrap_or(0);
                let next_gen = prev.max(s.machine.generation()).saturating_add(1);
                inner.session_generations.insert(id.clone(), next_gen);
                Self::revoke_session_or_probe_grants(&mut inner.grants, &id, &s.probe_serial);
            } else {
                Self::revoke_session_grants(&mut inner.grants, &id);
            }
            rem
        };
        if let Some(mut s) = removed {
            if s.trace_active {
                let _ = s.probe.stop_trace().await;
                s.trace_active = false;
            }
            s.machine.disconnect();
            let _ = s.probe.disconnect().await;
            s.probe.shutdown().await;
        }
        Ok(())
    }

    /// Reads one coalesced SampleBatch for the requested variable names.
    /// Returns `(batch, bus_read_count)`.
    pub async fn poll_once(
        &self,
        session_id: Option<&str>,
        var_names: &[String],
    ) -> McuResult<(SampleBatch, usize)> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();

        let mut resolved = Vec::with_capacity(var_names.len());
        for name in var_names {
            let v = s.symbols.resolve(name)?;
            if v.address.is_none() {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::SymbolResolve,
                    format!(
                        "Variable '{}' has no fixed storage address ({:?}): {}",
                        v.qualified_name,
                        v.writability,
                        v.reason.as_deref().unwrap_or("missing address")
                    ),
                    false,
                    "Run `mcu symbols <elf> --filter <name>` to inspect parsed addresses and types.",
                ));
            }
            if !matches!(
                v.region_kind,
                mcu_engine::MemoryRegionKind::LiveSharedRam | mcu_engine::MemoryRegionKind::GeneralRam
            ) {
                return Err(McuError::new(
                    ErrorCode::ForbiddenMemoryRegion,
                    FailureStage::BusRead,
                    format!(
                        "Variable '{}' is in {:?} (not readable RAM); refusing live watch.",
                        v.qualified_name, v.region_kind
                    ),
                    false,
                    "Choose a variable residing in RAM (.live / .data / .bss).",
                ));
            }
            if v.width.is_none() && v.scalar_type.is_none() {
                return Err(McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::SymbolResolve,
                    format!(
                        "Variable '{}' has unknown type/width ({:?}): {}",
                        v.qualified_name,
                        v.writability,
                        v.reason.as_deref().unwrap_or("missing DW_AT_type")
                    ),
                    false,
                    "Use explicit '<addr|symbol>:<type>' syntax (e.g. 'uwTick:u32') or inspect via `mcu symbols`.",
                ));
            }
            resolved.push(v);
        }

        let spans = coalesce_reads(&resolved, 256, 0);
        let bus_reads = spans.len();
        let start_ns = s.start_instant.elapsed().as_nanos() as u64;
        s.seq_counter = s.seq_counter.saturating_add(1);
        let seq = s.seq_counter;
        let source = if s.is_simulated {
            SampleSource::Simulated
        } else {
            SampleSource::DirectRam
        };

        let mut entries = Vec::with_capacity(resolved.len());
        let mut quality = SampleQuality::Valid;
        let mut board_tick: Option<u32> = None;

        for span in &spans {
            match s.probe.read_memory_bytes(span.start, span.len).await {
                Ok(buf) => {
                    for m in &span.members {
                        let end = (m.offset + m.width).min(buf.len());
                        let raw = buf[m.offset..end].to_vec();
                        let value = m.variable.scalar_type.and_then(|st| decode_scalar_bytes(st, &raw));
                        if m.variable.name == "tick" {
                            if let Some(mcu_engine::DecodedValue::U32(t)) = value {
                                board_tick = Some(t);
                            }
                        }
                        entries.push(SampleEntry {
                            variable: m.variable.name.clone(),
                            address: span.start + m.offset as u64,
                            raw_bytes: raw,
                            value,
                        });
                    }
                }
                Err(e) => {
                    quality = match e.code {
                        ErrorCode::HaltDetected => {
                            s.machine.report_unexpected_halt(&e.message);
                            SampleQuality::CoreHalted
                        }
                        ErrorCode::ProbeDisconnected => SampleQuality::Disconnected,
                        _ => SampleQuality::Timeout,
                    };
                    break;
                }
            }
        }

        let end_ns = s.start_instant.elapsed().as_nanos() as u64;
        let batch = SampleBatch {
            session_id: s.id.clone(),
            session_generation: s.machine.generation(),
            seq,
            host_start_ns: start_ns,
            host_end_ns: end_ns,
            board_tick,
            quality,
            source,
            entries,
        };

        if quality != SampleQuality::Valid {
            s.dropped_frames += 1;
        }

        // Bounded history ring (keep latest 1024 batches)
        if s.history.len() >= 1024 {
            s.history.remove(0);
            s.history_evicted_frames += 1;
        }
        s.history.push(batch.clone());
        Ok((batch, bus_reads))
    }

    pub async fn watch_summary(&self, session_id: Option<&str>) -> McuResult<WatchSummary> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();

        let mut valid_batches = 0usize;
        let mut latest_values = BTreeMap::new();
        let mut min_values = BTreeMap::new();
        let mut max_values = BTreeMap::new();
        let mut last_quality = None;
        let mut last_board_tick = None;

        for b in &s.history {
            last_quality = Some(b.quality);
            if b.board_tick.is_some() {
                last_board_tick = b.board_tick;
            }
            if b.quality == SampleQuality::Valid {
                valid_batches += 1;
                for e in &b.entries {
                    if let Some(val) = e.value.map(|v| v.as_f64()) {
                        latest_values.insert(e.variable.clone(), val);
                        min_values
                            .entry(e.variable.clone())
                            .and_modify(|m| { if val < *m { *m = val; } })
                            .or_insert(val);
                        max_values
                            .entry(e.variable.clone())
                            .and_modify(|m| { if val > *m { *m = val; } })
                            .or_insert(val);
                    }
                }
            }
        }

        Ok(WatchSummary {
            session_id: s.id.clone(),
            session_generation: s.machine.generation(),
            total_batches: s.history.len(),
            valid_batches,
            last_quality,
            last_board_tick,
            latest_values,
            min_values,
            max_values,
        })
    }

    pub async fn read_ring_buffer(
        &self,
        session_id: Option<&str>,
        ring_base: u64,
        max_entries: usize,
    ) -> McuResult<RingSnapshot> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        read_ring_snapshot(&s.probe, ring_base, max_entries, 4).await
    }

    pub async fn session_whitelist(&self, session_id: Option<&str>) -> McuResult<WhitelistConfig> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        Ok(s.whitelist.clone())
    }

    pub async fn session_history(&self, session_id: Option<&str>, limit: usize) -> McuResult<Vec<SampleBatch>> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        let start = s.history.len().saturating_sub(limit);
        Ok(s.history[start..].to_vec())
    }

    /// Creates a pending one-time AuthorizationGrant (Agent calls propose; local trusted user approves).
    pub async fn propose_tune(
        &self,
        req: &TuneRequest,
        ttl_ms: u64,
    ) -> McuResult<AuthorizationGrant> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, req.session_id.as_deref())?;
        let s = inner.sessions.get(&id).unwrap();
        let var = s.symbols.resolve(&req.variable)?;
        let addr = Self::check_var_tunable(&var)?;
        let st = var.scalar_type.unwrap();
        let new_bits = encode_scalar_bits(st, req.new_value)?;
        let Some(rule) = s.whitelist.find(&var.qualified_name, &var.name).cloned() else {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::PreWriteCheck,
                format!("Variable '{}' is not in the parameter whitelist.", var.qualified_name),
                false,
                "Add the parameter to whitelist.toml with explicit bounds and max_step.",
            ));
        };
        let old_bits = s.probe.read_memory_u32(addr).await?;
        let expect_bits = if let Some(b) = req.expect_raw_bits {
            if b != old_bits {
                return Err(McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::PreWriteCheck,
                    format!("Expected raw bits 0x{b:08x}, target currently holds 0x{old_bits:08x}"),
                    true,
                    "Re-read current value and resubmit tune.propose.",
                ));
            }
            b
        } else if let Some(v) = req.expect_value {
            let vb = encode_scalar_bits(st, v)?;
            if vb != old_bits {
                return Err(McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::PreWriteCheck,
                    format!("Expected value {v} (0x{vb:08x}), target currently holds 0x{old_bits:08x}"),
                    true,
                    "Re-read current value and resubmit tune.propose.",
                ));
            }
            vb
        } else {
            old_bits
        };
        let old_val = decode_scalar_bytes(st, &expect_bits.to_le_bytes())
            .map(|d| d.as_f64())
            .unwrap_or(0.0);
        s.whitelist.validate_write(&rule, old_val, req.new_value, req.mode, req.operating_mode.as_deref())?;

        let now = now_unix_ms();
        let grant_id = self.gen_id("grant");
        let grant = AuthorizationGrant {
            grant_id: grant_id.clone(),
            session_id: s.id.clone(),
            session_generation: s.machine.generation(),
            probe_serial: s.probe_serial.clone(),
            artifact_build_id: s.symbols.artifact.build_id.clone(),
            requested_by: req.operator.clone(),
            operation: GrantOperation::Tune {
                variable: var.qualified_name.clone(),
                address: addr,
                expect_raw_bits: expect_bits,
                new_raw_bits: new_bits,
                new_value: req.new_value,
                mode: req.mode,
                operating_mode: req.operating_mode.clone(),
            },
            status: GrantStatus::Pending,
            created_at_ms: now,
            expires_at_ms: now.saturating_add(ttl_ms),
            approved_by: None,
            decided_at_ms: None,
        };
        inner.grants.insert(grant_id, grant.clone());
        Ok(grant)
    }

    pub async fn list_grants(&self) -> Vec<AuthorizationGrant> {
        let inner = self.inner.lock().await;
        let mut out: Vec<_> = inner.grants.values().cloned().collect();
        out.sort_by_key(|g| g.created_at_ms);
        out
    }

    pub async fn approve_grant(&self, grant_id: &str, approver: &str) -> McuResult<AuthorizationGrant> {
        let mut inner = self.inner.lock().await;
        let g = inner.grants.get_mut(grant_id).ok_or_else(|| {
            McuError::new(ErrorCode::NotFound, FailureStage::Authorization, format!("Grant '{grant_id}' not found"), false, "Check `mcu auth list`.")
        })?;
        if now_unix_ms() > g.expires_at_ms {
            g.status = GrantStatus::Expired;
            return Err(McuError::new(ErrorCode::GrantExpired, FailureStage::Authorization, "Grant has expired.", false, "Propose a new request."));
        }
        if g.status != GrantStatus::Pending {
            return Err(McuError::new(ErrorCode::GrantAlreadyUsed, FailureStage::Authorization, format!("Grant is in state {:?}", g.status), false, "Only pending grants can be approved."));
        }
        g.status = GrantStatus::Approved;
        g.approved_by = Some(approver.to_string());
        g.decided_at_ms = Some(now_unix_ms());
        Ok(g.clone())
    }

    pub async fn deny_grant(&self, grant_id: &str, approver: &str) -> McuResult<AuthorizationGrant> {
        let mut inner = self.inner.lock().await;
        let g = inner.grants.get_mut(grant_id).ok_or_else(|| {
            McuError::new(ErrorCode::NotFound, FailureStage::Authorization, format!("Grant '{grant_id}' not found"), false, "Check `mcu auth list`.")
        })?;
        g.status = GrantStatus::Denied;
        g.approved_by = Some(approver.to_string());
        g.decided_at_ms = Some(now_unix_ms());
        Ok(g.clone())
    }

    fn check_var_tunable(var: &VariableRef) -> McuResult<u64> {
        if var.writability != Writability::Writable {
            return Err(McuError::new(
                ErrorCode::ForbiddenMemoryRegion,
                FailureStage::PreWriteCheck,
                format!(
                    "Variable '{}' is read-only ({:?}): {}",
                    var.qualified_name,
                    var.writability,
                    var.reason.as_deref().unwrap_or("")
                ),
                false,
                "Choose a naturally aligned 32-bit scalar in a writable .live shared RAM region.",
            ));
        }
        let addr = var.address.ok_or_else(|| {
            McuError::new(
                ErrorCode::ForbiddenMemoryRegion,
                FailureStage::PreWriteCheck,
                format!("Variable '{}' has no fixed address", var.qualified_name),
                false,
                "Check DWARF location info.",
            )
        })?;
        if addr % 4 != 0 {
            return Err(McuError::new(
                ErrorCode::UnalignedWrite,
                FailureStage::PreWriteCheck,
                format!("Variable '{}' address 0x{addr:08x} is not 4-byte aligned", var.qualified_name),
                false,
                "Align variable to 4 bytes.",
            ));
        }
        Ok(addr)
    }

    /// Executes a tuning request with full 4-step pre-write validation and idempotency.
    /// When `require_grant` is true (e.g. MCP tool calls), a locally approved one-time grant MUST be supplied.
    pub async fn execute_tune(
        &self,
        req: TuneRequest,
        require_grant: bool,
    ) -> McuResult<TuneReceipt> {
        let submitted_at = now_unix_ms();
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, req.session_id.as_deref())?;

        // Idempotency: duplicate request_id returns cached receipt with 0 new bus writes
        if let Some(existing) = inner.sessions.get(&id).unwrap().receipts.get(&req.request_id) {
            return Ok(existing.clone());
        }

        // Snapshot session metadata for pre-validation & grant binding before mutating anything
        let (session_gen, s_probe, s_build, can_tune, state_snapshot, var_res, whitelist_clone) = {
            let s = inner.sessions.get(&id).unwrap();
            (
                s.machine.generation(),
                s.probe_serial.clone(),
                s.symbols.artifact.build_id.clone(),
                s.machine.can_tune(),
                s.machine.state(),
                s.symbols.resolve(&req.variable),
                s.whitelist.clone(),
            )
        };

        let auth_scope = if require_grant {
            match req.grant_id {
                Some(ref gid) => format!("grant:{gid}"),
                None => "grant:missing".into(),
            }
        } else {
            "local_cli".into()
        };

        let record_reject = |inner: &mut ServiceInner, stage: FailureStage, err: McuError, addr: Option<u64>, old_bits: Option<u32>, old_val: Option<f64>| {
            let r = TuneReceipt {
                request_id: req.request_id.clone(),
                session_id: id.clone(),
                session_generation: session_gen,
                variable: req.variable.clone(),
                address: addr,
                operator: req.operator.clone(),
                auth_scope: auth_scope.clone(),
                mode: req.mode,
                status: TuneStatus::Rejected,
                evidence: EvidenceLevel::None,
                old_raw_bits: old_bits,
                old_value: old_val,
                new_raw_bits: None,
                new_value: Some(req.new_value),
                readback_raw_bits: None,
                readback_value: None,
                coop_ack_seq: None,
                effective_tick: None,
                failure_stage: Some(stage),
                error: Some(err.clone()),
                submitted_at_ms: submitted_at,
                completed_at_ms: now_unix_ms(),
            };
            inner.sessions.get_mut(&id).unwrap().receipts.insert(req.request_id.clone(), r);
            err
        };

        // Step 1: Identity & session authorization check
        if !can_tune {
            let err = McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Session state {state_snapshot:?} does not allow tuning."),
                false,
                "Ensure board identity is verified and whitelist is loaded.",
            );
            return Err(record_reject(&mut inner, FailureStage::Authorization, err, None, None, None));
        }

        // Resolve symbol & check writability
        let var = match var_res {
            Ok(v) => v,
            Err(err) => return Err(record_reject(&mut inner, FailureStage::SymbolResolve, err, None, None, None)),
        };
        let addr = match Self::check_var_tunable(&var) {
            Ok(a) => a,
            Err(err) => return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, var.address, None, None)),
        };
        let st = var.scalar_type.unwrap();

        // Step 2: Encode & reject NaN/Inf
        let new_bits = match encode_scalar_bits(st, req.new_value) {
            Ok(b) => b,
            Err(err) => return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), None, None)),
        };

        // Step 3: Whitelist check
        let Some(rule) = whitelist_clone.find(&var.qualified_name, &var.name).cloned() else {
            let err = McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::PreWriteCheck,
                format!("Variable '{}' is not in the parameter whitelist.", var.qualified_name),
                false,
                "Add the parameter to whitelist.toml with explicit bounds and max_step.",
            );
            return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), None, None));
        };

        // Re-read current value & compare raw expected bits
        let old_bits = inner.sessions.get(&id).unwrap().probe.read_memory_u32(addr).await?;
        let old_val = decode_scalar_bytes(st, &old_bits.to_le_bytes())
            .map(|d| d.as_f64())
            .unwrap_or(0.0);

        if let Some(exp_bits) = req.expect_raw_bits {
            if old_bits != exp_bits {
                let err = McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::PreWriteCheck,
                    format!("Expected raw bits 0x{exp_bits:08x}, target currently holds 0x{old_bits:08x}"),
                    true,
                    "Re-read current value and resubmit with updated expected bits.",
                );
                return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), Some(old_bits), Some(old_val)));
            }
        } else if let Some(exp_val) = req.expect_value {
            let exp_bits = encode_scalar_bits(st, exp_val)?;
            if old_bits != exp_bits {
                let err = McuError::new(
                    ErrorCode::StaleSample,
                    FailureStage::PreWriteCheck,
                    format!("Expected value {exp_val} (0x{exp_bits:08x}), target currently holds {old_val} (0x{old_bits:08x})"),
                    true,
                    "Re-read current value and resubmit with updated expectation.",
                );
                return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), Some(old_bits), Some(old_val)));
            }
        } else if !require_grant {
            // Direct local writes MUST supply an explicit expected value / raw bits for CAS safety
            let err = McuError::new(
                ErrorCode::InvalidInput,
                FailureStage::PreWriteCheck,
                "Missing expected baseline value (expect_raw_bits or expect_value required).",
                false,
                "Read current variable value first and pass --expect or --expect-bits.",
            );
            return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), Some(old_bits), Some(old_val)));
        }

        if let Err(err) = whitelist_clone.validate_write(&rule, old_val, req.new_value, req.mode, req.operating_mode.as_deref()) {
            return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), Some(old_bits), Some(old_val)));
        }

        // Validate ALL grant parameters strictly & consume atomically BEFORE any bus write
        if require_grant {
            let Some(ref gid) = req.grant_id else {
                let err = McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::Authorization,
                    "Tune execution requires a locally approved one-time grant_id.",
                    false,
                    "Call tune.propose, have the user run `mcu auth approve <grant_id>`, then retry.",
                );
                return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
            };
            let g = match inner.grants.get_mut(gid) {
                Some(g) => g,
                None => {
                    let err = McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Grant '{gid}' not found"), false, "Propose and approve a new grant.");
                    return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
                }
            };
            if g.status == GrantStatus::Consumed {
                let err = McuError::new(ErrorCode::GrantAlreadyUsed, FailureStage::Authorization, "Grant has already been consumed.", false, "Propose a new grant for another write.");
                return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
            }
            if g.status != GrantStatus::Approved {
                let err = McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Grant status is {:?}, not Approved.", g.status), false, "User must approve the grant locally first.");
                return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
            }
            if now_unix_ms() > g.expires_at_ms {
                g.status = GrantStatus::Expired;
                let err = McuError::new(ErrorCode::GrantExpired, FailureStage::Authorization, "Grant expired.", false, "Propose a new grant.");
                return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
            }
            if g.session_id != id || g.session_generation != session_gen || g.probe_serial != s_probe || g.artifact_build_id != s_build {
                let err = McuError::new(ErrorCode::SessionStale, FailureStage::Authorization, "Grant no longer matches active session generation, probe, or firmware.", false, "Propose a new grant for the current session.");
                return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
            }
            match &g.operation {
                GrantOperation::Tune {
                    variable: g_var,
                    address: g_addr,
                    expect_raw_bits: g_exp,
                    new_raw_bits: g_new_bits,
                    new_value: g_new_val,
                    mode: g_mode,
                    operating_mode: g_op_mode,
                } => {
                    if *g_var != var.qualified_name
                        || *g_addr != addr
                        || *g_new_bits != new_bits
                        || (*g_new_val - req.new_value).abs() > 1e-9
                        || *g_mode != req.mode
                        || *g_op_mode != req.operating_mode
                    {
                        let err = McuError::new(
                            ErrorCode::Unauthorized,
                            FailureStage::Authorization,
                            "Grant parameters do not match requested variable, address, new value, mode, or operating_mode.",
                            false,
                            "Propose and approve a new grant matching exact write parameters.",
                        );
                        return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
                    }
                    if *g_exp != old_bits {
                        let err = McuError::new(
                            ErrorCode::StaleSample,
                            FailureStage::PreWriteCheck,
                            format!("Grant expected raw bits 0x{g_exp:08x}, target currently holds 0x{old_bits:08x}"),
                            true,
                            "Target value changed after approval; propose and approve a new grant.",
                        );
                        return Err(record_reject(&mut inner, FailureStage::PreWriteCheck, err, Some(addr), Some(old_bits), Some(old_val)));
                    }
                }
                _ => {
                    let err = McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::Authorization,
                        "Grant operation type does not permit parameter tuning.",
                        false,
                        "Propose a tune grant for this operation.",
                    );
                    return Err(record_reject(&mut inner, FailureStage::Authorization, err, Some(addr), Some(old_bits), Some(old_val)));
                }
            }
            // Mark consumed atomically (single use)
            g.status = GrantStatus::Consumed;
        }

        let s = inner.sessions.get_mut(&id).unwrap();

        // Step 4: Write, flush, verify readback (or P1 cooperative commit)
        let receipt = match req.mode {
            TuneMode::DirectRam => {
                if let Err(err) = s.probe.write_memory_u32(addr, new_bits).await {
                    let status = if err.code == ErrorCode::WriteUnknown {
                        TuneStatus::ResultUnknown
                    } else {
                        TuneStatus::Rejected
                    };
                    let r = TuneReceipt {
                        request_id: req.request_id.clone(),
                        session_id: s.id.clone(),
                        session_generation: session_gen,
                        variable: var.qualified_name.clone(),
                        address: Some(addr),
                        operator: req.operator.clone(),
                        auth_scope: auth_scope.clone(),
                        mode: req.mode,
                        status,
                        evidence: EvidenceLevel::None,
                        old_raw_bits: Some(old_bits),
                        old_value: Some(old_val),
                        new_raw_bits: Some(new_bits),
                        new_value: Some(req.new_value),
                        readback_raw_bits: None,
                        readback_value: None,
                        coop_ack_seq: None,
                        effective_tick: None,
                        failure_stage: Some(FailureStage::BusWrite),
                        error: Some(err.clone()),
                        submitted_at_ms: submitted_at,
                        completed_at_ms: now_unix_ms(),
                    };
                    s.receipts.insert(req.request_id.clone(), r.clone());
                    return Ok(r);
                }
                let _ = s.probe.flush().await;
                let rb_bits = s.probe.read_memory_u32(addr).await?;
                let rb_val = decode_scalar_bytes(st, &rb_bits.to_le_bytes()).map(|d| d.as_f64());
                let matched = rb_bits == new_bits;
                TuneReceipt {
                    request_id: req.request_id.clone(),
                    session_id: s.id.clone(),
                    session_generation: session_gen,
                    variable: var.qualified_name.clone(),
                    address: Some(addr),
                    operator: req.operator.clone(),
                    auth_scope: auth_scope.clone(),
                    mode: req.mode,
                    status: if matched { TuneStatus::Applied } else { TuneStatus::ResultUnknown },
                    evidence: if matched { EvidenceLevel::ReadbackMatched } else { EvidenceLevel::None },
                    old_raw_bits: Some(old_bits),
                    old_value: Some(old_val),
                    new_raw_bits: Some(new_bits),
                    new_value: Some(req.new_value),
                    readback_raw_bits: Some(rb_bits),
                    readback_value: rb_val,
                    coop_ack_seq: None,
                    effective_tick: None,
                    failure_stage: if matched { None } else { Some(FailureStage::ReadbackVerify) },
                    error: None,
                    submitted_at_ms: submitted_at,
                    completed_at_ms: now_unix_ms(),
                }
            }
            TuneMode::FirmwareCooperative => {
                let ki_cur = if let Ok(ki_var) = s.symbols.resolve("ki_shadow") {
                    if let Some(ki_addr) = ki_var.address {
                        f32::from_bits(s.probe.read_memory_u32(ki_addr).await.unwrap_or(0))
                    } else {
                        0.05
                    }
                } else {
                    0.05
                };
                let coop_res = execute_coop_commit(
                    &s.probe,
                    s.coop_buf_addr,
                    req.new_value as f32,
                    ki_cur,
                    Duration::from_millis(500),
                )
                .await?;
                let rb_bits = s.probe.read_memory_u32(addr).await.unwrap_or(new_bits);
                let rb_val = decode_scalar_bytes(st, &rb_bits.to_le_bytes()).map(|d| d.as_f64());
                TuneReceipt {
                    request_id: req.request_id.clone(),
                    session_id: s.id.clone(),
                    session_generation: session_gen,
                    variable: var.qualified_name.clone(),
                    address: Some(addr),
                    operator: req.operator.clone(),
                    auth_scope: auth_scope.clone(),
                    mode: req.mode,
                    status: TuneStatus::Applied,
                    evidence: EvidenceLevel::FirmwareAdopted,
                    old_raw_bits: Some(old_bits),
                    old_value: Some(old_val),
                    new_raw_bits: Some(new_bits),
                    new_value: Some(req.new_value),
                    readback_raw_bits: Some(rb_bits),
                    readback_value: rb_val,
                    coop_ack_seq: Some(coop_res.ack_seq),
                    effective_tick: Some(coop_res.effective_tick),
                    failure_stage: None,
                    error: None,
                    submitted_at_ms: submitted_at,
                    completed_at_ms: now_unix_ms(),
                }
            }
        };

        s.receipts.insert(req.request_id.clone(), receipt.clone());
        let outcome_str = format!("{:?}", receipt.status);
        let probe_ser = s.probe_serial.clone();
        let build_id = s.symbols.artifact.build_id.clone();
        let sid = s.id.clone();
        drop(inner);

        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: receipt.operator.clone(),
            action: "tune.apply".into(),
            session_id: Some(sid),
            session_generation: Some(session_gen),
            probe_serial: Some(probe_ser),
            artifact_build_id: Some(build_id),
            details: serde_json::json!({
                "request_id": receipt.request_id,
                "variable": receipt.variable,
                "old_value": receipt.old_value,
                "new_value": receipt.new_value,
                "evidence": receipt.evidence,
            }),
            outcome: outcome_str,
        });
        Ok(receipt)
    }

    pub async fn plan_flash(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        verify: bool,
    ) -> McuResult<FlashPlan> {
        self.plan_flash_with_options(
            backend,
            elf_path,
            chip,
            &FlashOptions {
                verify,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn plan_flash_with_options(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
    ) -> McuResult<FlashPlan> {
        let probe = ProbeHandle::spawn(backend);
        let plan = probe
            .plan_flash_with_options(elf_path.to_path_buf(), chip, options.clone())
            .await;
        probe.shutdown().await;
        plan
    }

    fn optional_file_sha256(path: Option<&str>) -> McuResult<Option<String>> {
        let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let resolved = mcu_probe::resolve_pack_macro_path(p)?;
        let bytes = std::fs::read(&resolved).map_err(|e| McuError::io(FailureStage::FlashPlan, e))?;
        Ok(Some(mcu_symbols::elf::sha256_hex(&bytes)))
    }

    pub async fn propose_flash(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
        operator: &str,
        ttl_ms: u64,
    ) -> McuResult<(AuthorizationGrant, FlashPlan)> {
        let plan = self
            .plan_flash_with_options(backend, elf_path, chip, options)
            .await?;
        let flm_sha256 = Self::optional_file_sha256(options.flm_path.as_deref())?;
        let dbgconf_sha256 = Self::optional_file_sha256(options.dbgconf_path.as_deref())?;
        let erase_ranges: Vec<(u64, u64)> = plan.ranges.iter().map(|r| (r.start, r.end)).collect();
        let now = now_unix_ms();
        let grant_id = self.gen_id("grant");
        let grant = AuthorizationGrant {
            grant_id: grant_id.clone(),
            session_id: String::new(),
            session_generation: 0,
            probe_serial: plan.probe_serial.clone(),
            artifact_build_id: plan.elf_sha256.clone(),
            requested_by: operator.to_string(),
            operation: GrantOperation::Flash {
                artifact_build_id: plan.elf_sha256.clone(),
                elf_sha256: plan.elf_sha256.clone(),
                erase_ranges,
                elf_path: elf_path.to_string_lossy().into_owned(),
                chip: chip.to_string(),
                verify: options.verify,
                reset_and_run: options.reset_and_run,
                erase_mode: options.erase_mode,
                flm_sha256,
                dbgconf_sha256,
            },
            status: GrantStatus::Pending,
            created_at_ms: now,
            expires_at_ms: now.saturating_add(ttl_ms),
            approved_by: None,
            decided_at_ms: None,
        };
        self.inner.lock().await.grants.insert(grant_id.clone(), grant.clone());
        self.append_audit(&AuditEntry {
            timestamp_ms: now,
            actor: operator.to_string(),
            action: "flash.propose".into(),
            session_id: None,
            session_generation: None,
            probe_serial: Some(plan.probe_serial.clone()),
            artifact_build_id: Some(plan.elf_sha256.clone()),
            details: serde_json::json!({
                "grant_id": grant_id,
                "chip": chip,
                "elf_path": elf_path.to_string_lossy(),
                "total_bytes": plan.total_bytes,
                "verify": options.verify,
                "erase_mode": options.erase_mode,
                "flm_algorithm": plan.flm_algorithm,
            }),
            outcome: "pending".into(),
        });
        Ok((grant, plan))
    }

    pub async fn consume_flash_grant(
        &self,
        grant_id: &str,
        probe_serial: &str,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
    ) -> McuResult<String> {
        let elf_bytes = std::fs::read(elf_path).map_err(|e| McuError::io(FailureStage::FlashApply, e))?;
        let cur_elf_sha = mcu_symbols::elf::sha256_hex(&elf_bytes);
        let cur_flm_sha = Self::optional_file_sha256(options.flm_path.as_deref())?;
        let cur_dbgconf_sha = Self::optional_file_sha256(options.dbgconf_path.as_deref())?;
        let cur_elf_path = elf_path.to_string_lossy().into_owned();

        let mut inner = self.inner.lock().await;
        let g = inner.grants.get_mut(grant_id).ok_or_else(|| {
            McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Flash grant '{grant_id}' not found."),
                false,
                "Call flash.propose and approve the grant locally first.",
            )
        })?;
        if g.status == GrantStatus::Consumed {
            return Err(McuError::new(
                ErrorCode::GrantAlreadyUsed,
                FailureStage::Authorization,
                "Flash grant already consumed.",
                false,
                "Propose a new flash grant.",
            ));
        }
        if g.status != GrantStatus::Approved {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!("Flash grant status is {:?}, not Approved.", g.status),
                false,
                "Approve the flash grant locally first.",
            ));
        }
        if now_unix_ms() > g.expires_at_ms {
            g.status = GrantStatus::Expired;
            return Err(McuError::new(
                ErrorCode::GrantExpired,
                FailureStage::Authorization,
                "Flash grant expired.",
                false,
                "Propose a new flash grant.",
            ));
        }
        if g.probe_serial != probe_serial {
            return Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                format!(
                    "Flash grant probe mismatch: approved '{}', requested '{}'.",
                    g.probe_serial, probe_serial
                ),
                false,
                "Propose a new flash grant for this probe.",
            ));
        }
        match &g.operation {
            GrantOperation::Flash {
                elf_sha256,
                elf_path: g_elf_path,
                chip: g_chip,
                verify: g_verify,
                reset_and_run: g_reset,
                erase_mode: g_erase_mode,
                flm_sha256: g_flm_sha,
                dbgconf_sha256: g_dbgconf_sha,
                ..
            } if *elf_sha256 == cur_elf_sha
                && *g_elf_path == cur_elf_path
                && *g_chip == chip
                && *g_verify == options.verify
                && *g_reset == options.reset_and_run
                && *g_erase_mode == options.erase_mode
                && *g_flm_sha == cur_flm_sha
                && *g_dbgconf_sha == cur_dbgconf_sha =>
            {
                let sha = elf_sha256.clone();
                g.status = GrantStatus::Consumed;
                Ok(sha)
            }
            _ => Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                "Flash grant does not match current ELF digest, path, chip, erase mode, verify/reset flags, FLM, or dbgconf.",
                false,
                "Propose and approve a new flash grant matching the current parameters.",
            )),
        }
    }

    pub async fn apply_flash(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        verify: bool,
    ) -> McuResult<FlashResult> {
        self.apply_flash_with_options(
            backend,
            elf_path,
            chip,
            &FlashOptions {
                verify,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn apply_flash_with_options(
        &self,
        backend: Box<dyn ProbeBackend>,
        elf_path: &Path,
        chip: &str,
        options: &FlashOptions,
    ) -> McuResult<FlashResult> {
        let probe_info = backend.probe_info();
        // Unconditionally revoke prior firmware binding, grants, and session tune auth BEFORE flashing,
        // and collect active ProbeHandles on the same probe so we release the USB device before flashing.
        let handles_to_disconnect: Vec<(ProbeHandle, bool)> = {
            let mut inner = self.inner.lock().await;
            inner.flash_bindings.remove(&probe_info.serial);
            for g in inner.grants.values_mut() {
                if g.probe_serial == probe_info.serial
                    && matches!(g.status, GrantStatus::Pending | GrantStatus::Approved)
                {
                    g.status = GrantStatus::Revoked;
                }
            }
            let mut handles = Vec::new();
            for s in inner.sessions.values_mut() {
                if s.probe_serial == probe_info.serial {
                    let was_tracing = s.trace_active;
                    s.trace_active = false;
                    s.identity = None;
                    s.machine.set_sampling_active(false);
                    s.machine.set_pending_writes(0);
                    let _ = s.machine.enter_flashing();
                    handles.push((s.probe.clone(), was_tracing));
                }
            }
            handles
        };
        for (h, was_tracing) in handles_to_disconnect {
            if was_tracing {
                let _ = h.stop_trace().await;
            }
            let _ = h.disconnect().await;
        }

        let elf_bytes = match std::fs::read(elf_path) {
            Ok(b) => b,
            Err(e) => {
                let mut inner = self.inner.lock().await;
                for s in inner.sessions.values_mut() {
                    if s.probe_serial == probe_info.serial {
                        s.machine.invalidate_for_firmware_or_reset();
                    }
                }
                return Err(McuError::io(FailureStage::FlashApply, e));
            }
        };
        let sha = mcu_symbols::elf::sha256_hex(&elf_bytes);

        let probe = ProbeHandle::spawn(backend);
        if let Err(e) = probe
            .connect_for_flash_with_options(chip, options.clone())
            .await
        {
            probe.shutdown().await;
            let mut inner = self.inner.lock().await;
            for s in inner.sessions.values_mut() {
                if s.probe_serial == probe_info.serial {
                    s.machine.invalidate_for_firmware_or_reset();
                }
            }
            return Err(e);
        }
        let res = probe
            .apply_flash_with_options(elf_path.to_path_buf(), chip, options.clone())
            .await;
        let _ = probe.disconnect().await;
        probe.shutdown().await;

        let mut inner = self.inner.lock().await;
        let out = match res {
            Ok(r) if r.verified => {
                inner.flash_bindings.insert(probe_info.serial.clone(), sha.clone());
                for s in inner.sessions.values_mut() {
                    if s.probe_serial == probe_info.serial {
                        s.machine.finish_flashing();
                    }
                }
                Ok(r)
            }
            Ok(r) => {
                // Unverified flash: keep old binding removed and exit Flashing state
                for s in inner.sessions.values_mut() {
                    if s.probe_serial == probe_info.serial {
                        s.machine.invalidate_for_firmware_or_reset();
                    }
                }
                Ok(r)
            }
            Err(e) => {
                // Failed flash: keep old binding removed and exit Flashing state
                for s in inner.sessions.values_mut() {
                    if s.probe_serial == probe_info.serial {
                        s.machine.invalidate_for_firmware_or_reset();
                    }
                }
                Err(e)
            }
        };
        drop(inner);

        let outcome = match &out {
            Ok(r) if r.verified => "verified",
            Ok(_) => "unverified",
            Err(_) => "failed",
        };
        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: "system".into(),
            action: "flash.apply".into(),
            session_id: None,
            session_generation: None,
            probe_serial: Some(probe_info.serial),
            artifact_build_id: Some(sha),
            details: serde_json::json!({
                "chip": chip,
                "elf_path": elf_path.to_string_lossy(),
                "verify": options.verify,
                "erase_mode": options.erase_mode,
                "flm_path": options.flm_path,
                "dbgconf_path": options.dbgconf_path,
                "bytes_written": out.as_ref().ok().map(|r| r.bytes_written),
                "flm_algorithm": out.as_ref().ok().and_then(|r| r.flm_algorithm.clone()),
            }),
            outcome: outcome.into(),
        });
        out
    }

    pub async fn prepare_external_flash(&self, probe_serial: Option<&str>) {
        let handles_to_disconnect: Vec<(ProbeHandle, bool)> = {
            let mut inner = self.inner.lock().await;
            let matches = |serial: &str| match probe_serial {
                Some(target) if !target.trim().is_empty() => serial == target,
                _ => true,
            };
            let keys_to_remove: Vec<String> = inner
                .flash_bindings
                .keys()
                .filter(|k| matches(k))
                .cloned()
                .collect();
            for k in keys_to_remove {
                inner.flash_bindings.remove(&k);
            }
            for g in inner.grants.values_mut() {
                if matches(&g.probe_serial)
                    && matches!(g.status, GrantStatus::Pending | GrantStatus::Approved)
                {
                    g.status = GrantStatus::Revoked;
                }
            }
            let mut handles = Vec::new();
            for s in inner.sessions.values_mut() {
                if matches(&s.probe_serial) {
                    let was_tracing = s.trace_active;
                    s.trace_active = false;
                    s.identity = None;
                    s.machine.invalidate_for_firmware_or_reset();
                    handles.push((s.probe.clone(), was_tracing));
                }
            }
            handles
        };
        for (h, was_tracing) in handles_to_disconnect {
            if was_tracing {
                let _ = h.stop_trace().await;
            }
            let _ = h.disconnect().await;
        }
    }

    pub async fn erase_flash(
        &self,
        backend: Box<dyn ProbeBackend>,
        chip: &str,
    ) -> McuResult<FlashEraseResult> {
        let probe_info = backend.probe_info();
        // Unconditionally revoke prior firmware binding, grants, and session tune auth BEFORE erasing,
        // and release matching active probe handles.
        let handles_to_disconnect: Vec<(ProbeHandle, bool)> = {
            let mut inner = self.inner.lock().await;
            inner.flash_bindings.remove(&probe_info.serial);
            for g in inner.grants.values_mut() {
                if g.probe_serial == probe_info.serial
                    && matches!(g.status, GrantStatus::Pending | GrantStatus::Approved)
                {
                    g.status = GrantStatus::Revoked;
                }
            }
            let mut handles = Vec::new();
            for s in inner.sessions.values_mut() {
                if s.probe_serial == probe_info.serial {
                    let was_tracing = s.trace_active;
                    s.trace_active = false;
                    s.identity = None;
                    s.machine.set_sampling_active(false);
                    s.machine.set_pending_writes(0);
                    let _ = s.machine.enter_flashing();
                    handles.push((s.probe.clone(), was_tracing));
                }
            }
            handles
        };
        for (h, was_tracing) in handles_to_disconnect {
            if was_tracing {
                let _ = h.stop_trace().await;
            }
            let _ = h.disconnect().await;
        }

        let probe = ProbeHandle::spawn(backend);
        if let Err(e) = probe.connect_for_flash(chip).await {
            probe.shutdown().await;
            let mut inner = self.inner.lock().await;
            for s in inner.sessions.values_mut() {
                if s.probe_serial == probe_info.serial {
                    s.machine.invalidate_for_firmware_or_reset();
                }
            }
            return Err(e);
        }
        let res = probe.erase_flash(chip).await;
        let _ = probe.disconnect().await;
        probe.shutdown().await;

        let mut inner = self.inner.lock().await;
        for s in inner.sessions.values_mut() {
            if s.probe_serial == probe_info.serial {
                s.machine.invalidate_for_firmware_or_reset();
            }
        }
        res
    }

    fn build_trace_status(s: &LiveSession) -> TraceStatus {
        let cfg = s.trace_config.clone().unwrap_or_default();
        TraceStatus {
            active: s.trace_active,
            session_id: s.id.clone(),
            core_clock_hz: cfg.core_clock_hz,
            swo_baud_hz: cfg.swo_baud_hz,
            mode: cfg.mode,
            itm_enable_mask: cfg.itm_enable_mask,
            total_bytes: s.trace_total_bytes,
            total_packets: s.trace_seq,
            dropped_events: s.trace_dropped,
            overflow_count: s.trace_overflows,
        }
    }

    pub async fn trace_start(
        &self,
        session_id: Option<&str>,
        config: TraceConfig,
    ) -> McuResult<TraceStatus> {
        let (id, probe) = {
            let inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let s = inner.sessions.get(&id).unwrap();
            if matches!(s.machine.state(), SessionState::Disconnected | SessionState::Flashing) {
                return Err(McuError::new(
                    ErrorCode::SessionStale,
                    FailureStage::ProbeConnect,
                    format!("Cannot start trace in session state {:?}.", s.machine.state()),
                    false,
                    "Open an active Live Debug session first.",
                ));
            }
            (id, s.probe.clone())
        };
        probe.start_trace(config.clone()).await?;
        let mut inner = self.inner.lock().await;
        let s = inner.sessions.get_mut(&id).ok_or_else(|| {
            McuError::new(ErrorCode::SessionStale, FailureStage::ProbeConnect, "Session closed.", false, "Reopen session.")
        })?;
        s.trace_active = true;
        s.trace_config = Some(config);
        s.trace_decoder.clear();
        Ok(Self::build_trace_status(s))
    }

    pub async fn trace_stop(&self, session_id: Option<&str>) -> McuResult<TraceStatus> {
        let (id, probe) = {
            let inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let s = inner.sessions.get(&id).unwrap();
            (id, s.probe.clone())
        };
        let _ = probe.stop_trace().await;
        let mut inner = self.inner.lock().await;
        let s = inner.sessions.get_mut(&id).ok_or_else(|| {
            McuError::new(ErrorCode::SessionStale, FailureStage::ProbeConnect, "Session closed.", false, "Reopen session.")
        })?;
        s.trace_active = false;
        Ok(Self::build_trace_status(s))
    }

    pub async fn trace_poll(
        &self,
        session_id: Option<&str>,
        after_seq: u64,
        port_filter: Option<u8>,
        limit: usize,
    ) -> McuResult<TracePollResult> {
        let limit = limit.clamp(1, 1000);
        let (id, probe, active) = {
            let inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let s = inner.sessions.get(&id).unwrap();
            (id, s.probe.clone(), s.trace_active)
        };
        let raw_bytes = if active {
            probe.read_trace_bytes().await.unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut inner = self.inner.lock().await;
        let s = inner.sessions.get_mut(&id).ok_or_else(|| {
            McuError::new(ErrorCode::SessionStale, FailureStage::BusRead, "Session closed.", false, "Reopen session.")
        })?;
        if !raw_bytes.is_empty() {
            s.trace_total_bytes = s.trace_total_bytes.saturating_add(raw_bytes.len() as u64);
            let packets = s.trace_decoder.feed(&raw_bytes);
            let now = now_unix_ms();
            for pkt in packets {
                s.trace_seq = s.trace_seq.saturating_add(1);
                let seq = s.trace_seq;
                let ev = match pkt {
                    DecodedTracePacket::Sync => TraceEvent {
                        seq,
                        timestamp_ms: now,
                        kind: "sync".into(),
                        port: None,
                        text: None,
                        raw_hex: "00..80".into(),
                        value: None,
                    },
                    DecodedTracePacket::Overflow => {
                        s.trace_overflows = s.trace_overflows.saturating_add(1);
                        TraceEvent {
                            seq,
                            timestamp_ms: now,
                            kind: "overflow".into(),
                            port: None,
                            text: Some("[SWO OVERFLOW]".into()),
                            raw_hex: "70".into(),
                            value: None,
                        }
                    }
                    DecodedTracePacket::Timestamp { tc, delta } => TraceEvent {
                        seq,
                        timestamp_ms: now,
                        kind: "timestamp".into(),
                        port: None,
                        text: Some(format!("tc={tc} +{delta}")),
                        raw_hex: format!("{delta:x}"),
                        value: Some(delta),
                    },
                    DecodedTracePacket::Itm { port, payload } => {
                        let txt = String::from_utf8_lossy(&payload).into_owned();
                        if port == 0 {
                            s.trace_itm_console.push_str(&txt);
                            if s.trace_itm_console.len() > 131_072 {
                                let drain = s.trace_itm_console.len() - 65_536;
                                let safe_drain = s
                                    .trace_itm_console
                                    .char_indices()
                                    .map(|(i, _)| i)
                                    .find(|&i| i >= drain)
                                    .unwrap_or(drain);
                                s.trace_itm_console.drain(0..safe_drain);
                            }
                        }
                        let hex = payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
                        TraceEvent {
                            seq,
                            timestamp_ms: now,
                            kind: "itm".into(),
                            port: Some(port),
                            text: Some(txt),
                            raw_hex: hex,
                            value: None,
                        }
                    }
                    DecodedTracePacket::DwtPc { pc } => TraceEvent {
                        seq,
                        timestamp_ms: now,
                        kind: "dwt_pc".into(),
                        port: None,
                        text: Some(format!("PC=0x{pc:08X}")),
                        raw_hex: format!("{pc:08x}"),
                        value: Some(pc),
                    },
                    DecodedTracePacket::DwtException { number, function } => TraceEvent {
                        seq,
                        timestamp_ms: now,
                        kind: "dwt_exc".into(),
                        port: None,
                        text: Some(format!("IRQ#{number} fn={function}")),
                        raw_hex: format!("{number:04x}"),
                        value: Some(number as u32),
                    },
                    DecodedTracePacket::DwtEvent { mask } => TraceEvent {
                        seq,
                        timestamp_ms: now,
                        kind: "dwt_event".into(),
                        port: None,
                        text: Some(format!("mask=0x{mask:02X}")),
                        raw_hex: format!("{mask:02x}"),
                        value: Some(mask as u32),
                    },
                    DecodedTracePacket::DwtData { disc, payload } => {
                        let hex = payload.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
                        TraceEvent {
                            seq,
                            timestamp_ms: now,
                            kind: "dwt_data".into(),
                            port: Some(disc),
                            text: None,
                            raw_hex: hex,
                            value: None,
                        }
                    }
                };
                if s.trace_events.len() >= 4096 {
                    s.trace_events.pop_front();
                    s.trace_dropped = s.trace_dropped.saturating_add(1);
                }
                s.trace_events.push_back(ev);
            }
        }
        let events: Vec<TraceEvent> = s
            .trace_events
            .iter()
            .filter(|e| e.seq > after_seq && port_filter.is_none_or(|p| e.port == Some(p)))
            .take(limit)
            .cloned()
            .collect();
        let next_seq = events.last().map(|e| e.seq).unwrap_or(after_seq.max(s.trace_seq));
        let status = Self::build_trace_status(s);
        let itm_text = s.trace_itm_console.clone();
        Ok(TracePollResult {
            status,
            events,
            itm_text,
            next_seq,
        })
    }

    pub async fn trace_clear(&self, session_id: Option<&str>) -> McuResult<()> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        s.trace_events.clear();
        s.trace_itm_console.clear();
        s.trace_decoder.clear();
        Ok(())
    }

    pub async fn run_dbgconf(
        &self,
        session_id: Option<&str>,
        path: &Path,
        chip: &str,
        stop_on_error: bool,
        dry_run: bool,
    ) -> McuResult<DbgConfReport> {
        let report = if dry_run {
            mcu_probe::dbgconf::execute_dbgconf(
                path,
                chip,
                stop_on_error,
                true,
                &mut mcu_probe::dbgconf::NoopBus,
            )?
        } else {
            let probe = {
                let inner = self.inner.lock().await;
                let id = Self::pick_session_id(&inner, session_id)?;
                let s = inner.sessions.get(&id).unwrap();
                if matches!(s.machine.state(), SessionState::Disconnected | SessionState::Flashing) {
                    return Err(McuError::new(
                        ErrorCode::SessionStale,
                        FailureStage::ProbeConnect,
                        format!("Cannot run .dbgconf in session state {:?}.", s.machine.state()),
                        false,
                        "Open an active Live Debug session first.",
                    ));
                }
                s.probe.clone()
            };
            probe
                .run_dbgconf(path.to_path_buf(), chip, stop_on_error, false)
                .await?
        };
        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: "system".into(),
            action: "dbgconf.run".into(),
            session_id: session_id.map(|s| s.to_string()),
            session_generation: None,
            probe_serial: None,
            artifact_build_id: None,
            details: serde_json::json!({
                "path": path.to_string_lossy(),
                "chip": chip,
                "dry_run": dry_run,
                "applied_writes": report.applied_writes,
                "errors": report.errors.len(),
            }),
            outcome: if report.errors.is_empty() { "ok" } else { "partial" }.into(),
        });
        Ok(report)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn propose_build(
        &self,
        project_path: &str,
        target_or_preset: &str,
        mode: &str,
        tool_path: &str,
        working_dir: &str,
        scripts_sha256: &str,
        operator: &str,
        ttl_ms: u64,
    ) -> McuResult<AuthorizationGrant> {
        let now = now_unix_ms();
        let grant_id = self.gen_id("grant");
        let grant = AuthorizationGrant {
            grant_id: grant_id.clone(),
            session_id: String::new(),
            session_generation: 0,
            probe_serial: String::new(),
            artifact_build_id: String::new(),
            requested_by: operator.to_string(),
            operation: GrantOperation::Build {
                project_path: project_path.to_string(),
                target_or_preset: target_or_preset.to_string(),
                mode: mode.to_string(),
                tool_path: tool_path.to_string(),
                working_dir: working_dir.to_string(),
                scripts_sha256: scripts_sha256.to_string(),
            },
            status: GrantStatus::Pending,
            created_at_ms: now,
            expires_at_ms: now.saturating_add(ttl_ms),
            approved_by: None,
            decided_at_ms: None,
        };
        self.inner.lock().await.grants.insert(grant_id, grant.clone());
        Ok(grant)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn consume_build_grant(
        &self,
        grant_id: &str,
        project_path: &str,
        target_or_preset: &str,
        mode: &str,
        tool_path: &str,
        working_dir: &str,
        scripts_sha256: &str,
    ) -> McuResult<(String, String)> {
        let mut inner = self.inner.lock().await;
        let g = inner.grants.get_mut(grant_id).ok_or_else(|| {
            McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Grant '{grant_id}' not found"), false, "Call build.propose and approve locally.")
        })?;
        if g.status == GrantStatus::Consumed {
            return Err(McuError::new(ErrorCode::GrantAlreadyUsed, FailureStage::Authorization, "Build grant already consumed.", false, "Propose a new build grant."));
        }
        if g.status != GrantStatus::Approved {
            return Err(McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Build grant status is {:?}, not Approved.", g.status), false, "Approve the build grant locally first."));
        }
        if now_unix_ms() > g.expires_at_ms {
            g.status = GrantStatus::Expired;
            return Err(McuError::new(ErrorCode::GrantExpired, FailureStage::Authorization, "Build grant expired.", false, "Propose a new build grant."));
        }
        match &g.operation {
            GrantOperation::Build {
                project_path: gp,
                target_or_preset: gt,
                mode: gm,
                tool_path: gtool,
                working_dir: gwd,
                scripts_sha256: gscripts,
            } if gp == project_path
                && gt == target_or_preset
                && gm == mode
                && gtool == tool_path
                && gwd == working_dir
                && gscripts == scripts_sha256 =>
            {
                let res = (gtool.clone(), gwd.clone());
                g.status = GrantStatus::Consumed;
                Ok(res)
            }
            _ => Err(McuError::new(
                ErrorCode::Unauthorized,
                FailureStage::Authorization,
                "Build grant does not match requested project, target, mode, tool path, working directory, or scripts.",
                false,
                "Approve a new build grant matching the current build configuration.",
            )),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn propose_register_write(
        &self,
        session_id: Option<&str>,
        svd_path: &Path,
        peripheral: &str,
        register: &str,
        mask: u32,
        value: u32,
        operator: &str,
        ttl_ms: u64,
    ) -> McuResult<AuthorizationGrant> {
        let svd_canon = Self::check_path_in_workspace(&self.workspace_root, svd_path)?;
        let svd_bytes = std::fs::read(&svd_canon).map_err(|e| McuError::io(FailureStage::RegisterGuard, e))?;
        let svd_sha256 = mcu_symbols::elf::sha256_hex(&svd_bytes);
        let db = SvdDatabase::parse_xml(&String::from_utf8_lossy(&svd_bytes))?;
        let reg = db.describe(peripheral, register)?;
        db.check_write(reg, mask)?;

        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        let now = now_unix_ms();
        let grant_id = self.gen_id("grant");
        let grant = AuthorizationGrant {
            grant_id: grant_id.clone(),
            session_id: s.id.clone(),
            session_generation: s.machine.generation(),
            probe_serial: s.probe_serial.clone(),
            artifact_build_id: s.symbols.artifact.build_id.clone(),
            requested_by: operator.to_string(),
            operation: GrantOperation::RegisterWrite {
                svd_path: svd_canon.to_string_lossy().into_owned(),
                svd_sha256,
                peripheral: reg.peripheral.clone(),
                register: reg.name.clone(),
                address: reg.address,
                mask,
                value,
            },
            status: GrantStatus::Pending,
            created_at_ms: now,
            expires_at_ms: now.saturating_add(ttl_ms),
            approved_by: None,
            decided_at_ms: None,
        };
        inner.grants.insert(grant_id, grant.clone());
        Ok(grant)
    }

    pub async fn svd_describe(
        &self,
        svd_path: &Path,
        peripheral: &str,
        register: &str,
    ) -> McuResult<SvdRegister> {
        let db = SvdDatabase::load_file(svd_path)?;
        db.describe(peripheral, register).cloned()
    }

    pub async fn svd_read(
        &self,
        session_id: Option<&str>,
        svd_path: &Path,
        peripheral: &str,
        register: &str,
        is_polling: bool,
    ) -> McuResult<u32> {
        let db = SvdDatabase::load_file(svd_path)?;
        let reg = db.describe(peripheral, register)?;
        db.check_read(reg, is_polling)?;
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        s.probe.read_memory_u32(reg.address).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn svd_write(
        &self,
        session_id: Option<&str>,
        svd_path: &Path,
        peripheral: &str,
        register: &str,
        mask: u32,
        value: u32,
        grant_id: Option<&str>,
        require_grant: bool,
    ) -> McuResult<()> {
        let svd_canon = if require_grant {
            Self::check_path_in_workspace(&self.workspace_root, svd_path)?
        } else {
            svd_path.canonicalize().unwrap_or_else(|_| svd_path.to_path_buf())
        };
        let svd_bytes = std::fs::read(&svd_canon).map_err(|e| McuError::io(FailureStage::RegisterGuard, e))?;
        let svd_sha256 = mcu_symbols::elf::sha256_hex(&svd_bytes);
        let db = SvdDatabase::parse_xml(&String::from_utf8_lossy(&svd_bytes))?;
        let reg = db.describe(peripheral, register)?;
        db.check_write(reg, mask)?;

        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let (session_gen, s_probe, s_build) = {
            let s = inner.sessions.get(&id).unwrap();
            (s.machine.generation(), s.probe_serial.clone(), s.symbols.artifact.build_id.clone())
        };

        if require_grant {
            let Some(gid) = grant_id.filter(|g| !g.trim().is_empty()) else {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::Authorization,
                    "register.write requires a locally approved one-time grant_id.",
                    false,
                    "Call register.propose_write and approve locally first.",
                ));
            };
            let g = inner.grants.get_mut(gid).ok_or_else(|| {
                McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Grant '{gid}' not found"), false, "Propose and approve a register write grant.")
            })?;
            if g.status == GrantStatus::Consumed {
                return Err(McuError::new(ErrorCode::GrantAlreadyUsed, FailureStage::Authorization, "Grant has already been consumed.", false, "Propose a new grant."));
            }
            if g.status != GrantStatus::Approved {
                return Err(McuError::new(ErrorCode::Unauthorized, FailureStage::Authorization, format!("Grant status is {:?}, not Approved.", g.status), false, "Approve the grant locally first."));
            }
            if now_unix_ms() > g.expires_at_ms {
                g.status = GrantStatus::Expired;
                return Err(McuError::new(ErrorCode::GrantExpired, FailureStage::Authorization, "Grant expired.", false, "Propose a new grant."));
            }
            if g.session_id != id || g.session_generation != session_gen || g.probe_serial != s_probe || g.artifact_build_id != s_build {
                return Err(McuError::new(ErrorCode::SessionStale, FailureStage::Authorization, "Grant no longer matches active session, probe, or firmware.", false, "Propose a new grant."));
            }
            let svd_str = svd_canon.to_string_lossy();
            match &g.operation {
                GrantOperation::RegisterWrite {
                    svd_path: gp,
                    svd_sha256: gsha,
                    peripheral: gper,
                    register: greg,
                    address: gaddr,
                    mask: gmask,
                    value: gval,
                } if *gp == svd_str
                    && *gsha == svd_sha256
                    && gper.eq_ignore_ascii_case(&reg.peripheral)
                    && greg.eq_ignore_ascii_case(&reg.name)
                    && *gaddr == reg.address
                    && *gmask == mask
                    && *gval == value =>
                {
                    g.status = GrantStatus::Consumed;
                }
                _ => {
                    return Err(McuError::new(
                        ErrorCode::Unauthorized,
                        FailureStage::Authorization,
                        "Register write grant does not match SVD, peripheral, register, address, mask, or value.",
                        false,
                        "Propose and approve a new grant matching the exact register write.",
                    ));
                }
            }
        }

        let s = inner.sessions.get(&id).unwrap();
        let current = s.probe.read_memory_u32(reg.address).await?;
        let next = (current & !mask) | (value & mask);
        s.probe.write_memory_u32(reg.address, next).await?;
        s.probe.flush().await
    }

    async fn build_debug_snapshot(
        s: &LiveSession,
        halted: bool,
        regs: Option<CoreRegisters>,
        halt_call_count: u64,
    ) -> DebugSnapshot {
        let call_stack: Vec<StackFrame> = if halted {
            if let Some(ref r) = regs {
                let sp = r.sp as u64;
                let stack_base = sp.saturating_sub(64);
                let max_len = s
                    .symbols
                    .regions
                    .iter()
                    .find(|reg| sp >= reg.start && sp < reg.end)
                    .map(|reg| reg.end.saturating_sub(stack_base).min(2048) as usize)
                    .unwrap_or(2048);
                let stack_buf = if max_len > 0 {
                    s.probe
                        .read_memory_bytes(stack_base, max_len)
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let mut reader = |addr: u64, len: usize| -> Option<Vec<u8>> {
                    if stack_buf.is_empty() || addr < stack_base {
                        return None;
                    }
                    let off = (addr - stack_base) as usize;
                    let end = off.checked_add(len)?;
                    if end <= stack_buf.len() {
                        Some(stack_buf[off..end].to_vec())
                    } else {
                        None
                    }
                };
                mcu_symbols::unwind::unwind_call_stack(&s.symbols, r, &mut reader)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        let breakpoint_details: Vec<BreakpointInfo> = s
            .breakpoints
            .iter()
            .map(|&addr| {
                if let Some(meta) = s.breakpoint_meta.get(&addr) {
                    meta.clone()
                } else {
                    let frame = s.symbols.resolve_address_to_frame(0, addr);
                    BreakpointInfo {
                        address: addr,
                        file: frame.file,
                        line: frame.line,
                        requested_line: frame.line,
                        symbol: frame.symbol,
                        enabled: true,
                    }
                }
            })
            .collect();

        DebugSnapshot {
            session_id: s.id.clone(),
            mode: if halted { "halted_debug".into() } else { "live_no_halt".into() },
            halted,
            pc: regs.as_ref().map(|r| (r.pc & !1) as u64),
            sp: regs.as_ref().map(|r| r.sp as u64),
            lr: regs.as_ref().map(|r| r.lr as u64),
            registers: regs,
            call_stack,
            breakpoints: s.breakpoints.iter().copied().collect(),
            breakpoint_details,
            warnings: Vec::new(),
            halt_call_count,
        }
    }

    async fn rearm_hw_breakpoints(s: &mut LiveSession, addrs: &[u64]) -> Vec<String> {
        let mut warnings = Vec::new();
        for &bp in addrs {
            let aligned = bp & !1;
            match s.probe.set_hw_breakpoint(aligned).await {
                Ok(()) => {
                    if let Some(meta) = s.breakpoint_meta.get_mut(&aligned) {
                        meta.enabled = true;
                    }
                }
                Err(e) => {
                    let meta = s.breakpoint_meta.entry(aligned).or_insert_with(|| {
                        let frame = s.symbols.resolve_address_to_frame(0, aligned);
                        BreakpointInfo {
                            address: aligned,
                            file: frame.file,
                            line: frame.line,
                            requested_line: frame.line,
                            symbol: frame.symbol,
                            enabled: false,
                        }
                    });
                    meta.enabled = false;
                    let loc = if let (Some(f), Some(ln)) = (meta.file.as_deref(), meta.line) {
                        let base = f.rsplit(['/', '\\']).next().unwrap_or(f);
                        format!(" ({base}:{ln})")
                    } else if let Some(ref sym) = meta.symbol {
                        format!(" ({sym})")
                    } else {
                        String::new()
                    };
                    warnings.push(format!(
                        "Failed to restore hardware breakpoint at 0x{aligned:08x}{loc}: {}",
                        e.message
                    ));
                }
            }
        }
        warnings
    }

    async fn step_one_instruction(s: &mut LiveSession, cur_pc: u64) -> McuResult<(CoreRegisters, Vec<String>)> {
        let aligned = cur_pc & !1;
        if s.breakpoints.contains(&aligned) {
            let _ = s.probe.clear_hw_breakpoint(aligned).await;
            let res = s.probe.step_core().await;
            let warnings = Self::rearm_hw_breakpoints(s, &[aligned]).await;
            res.map(|regs| (regs, warnings))
        } else {
            s.probe.step_core().await.map(|regs| (regs, Vec::new()))
        }
    }

    async fn step_off_breakpoint_if_needed(s: &mut LiveSession, pc: u64) -> Vec<String> {
        let aligned = pc & !1;
        if s.breakpoints.contains(&aligned) {
            let _ = s.probe.clear_hw_breakpoint(aligned).await;
            let _ = s.probe.step_core().await;
            Self::rearm_hw_breakpoints(s, &[aligned]).await
        } else {
            Vec::new()
        }
    }

    async fn run_with_temp_breakpoint(
        s: &mut LiveSession,
        target_addr: u64,
        timeout: Duration,
    ) -> McuResult<(bool, Option<CoreRegisters>, Vec<String>)> {
        let aligned = target_addr & !1;
        let already_user_bp = s.breakpoints.contains(&aligned);
        let start_pc = (s.probe.read_core_registers().await?.pc & !1) as u64;
        let mut warnings = Vec::new();
        if start_pc == aligned {
            let (_, w) = Self::step_one_instruction(s, start_pc).await?;
            warnings.extend(w);
            if !already_user_bp {
                s.probe.set_hw_breakpoint(aligned).await?;
            }
        } else {
            if !already_user_bp {
                s.probe.set_hw_breakpoint(aligned).await?;
            }
            if start_pc != 0 && s.breakpoints.contains(&start_pc) {
                warnings.extend(Self::step_off_breakpoint_if_needed(s, start_pc).await);
            }
        }

        let cont_res = s.probe.continue_core().await;
        let mut halted = false;
        let mut poll_err: Option<McuError> = None;
        if cont_res.is_ok() {
            let deadline = Instant::now() + timeout;
            loop {
                match s.probe.is_core_halted().await {
                    Ok(true) => {
                        halted = true;
                        break;
                    }
                    Ok(false) => {
                        if Instant::now() >= deadline {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    Err(e) => {
                        poll_err = Some(e);
                        break;
                    }
                }
            }
        }

        if !already_user_bp {
            let _ = s.probe.clear_hw_breakpoint(aligned).await;
        }
        cont_res?;
        if let Some(err) = poll_err {
            return Err(err);
        }

        if halted {
            let regs = s.probe.read_core_registers().await?;
            Ok((true, Some(regs), warnings))
        } else {
            Ok((false, None, warnings))
        }
    }

    pub async fn debug_state(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            Some(s.probe.read_core_registers().await?)
        } else {
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, halted, regs, halt_call_count).await)
    }

    pub async fn debug_halt(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let regs = s.probe.halt_core().await?;
        s.machine.enter_halted_debug();
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, true, Some(regs), halt_call_count).await)
    }

    pub async fn debug_write_variable(
        &self,
        session_id: Option<&str>,
        variable: &str,
        new_value: f64,
    ) -> McuResult<serde_json::Value> {
        let (resp, probe_serial, build_id, session_gen, actual_sid) = {
            let inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let s = inner.sessions.get(&id).unwrap();
            if matches!(s.machine.state(), SessionState::Disconnected | SessionState::Flashing) {
                return Err(McuError::new(
                    ErrorCode::SessionStale,
                    FailureStage::PreWriteCheck,
                    format!("Cannot write variable in session state {:?}.", s.machine.state()),
                    false,
                    "Open an active debug session first.",
                ));
            }
            let var = s.symbols.resolve(variable)?;
            let Some(addr) = var.address else {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!("Variable '{}' has no fixed memory address.", var.qualified_name),
                    false,
                    "Only variables with fixed RAM addresses can be written.",
                ));
            };
            let Some(st) = var.scalar_type else {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!("Variable '{}' has unsupported or non-scalar type.", var.qualified_name),
                    false,
                    "Use a scalar variable (u8/i8/u16/i16/u32/i32/f32).",
                ));
            };
            if var.qualifiers.is_const {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!("Variable '{}' is const-qualified (read-only).", var.qualified_name),
                    false,
                    "Remove const qualifier to modify in RAM.",
                ));
            }
            if matches!(
                var.region_kind,
                MemoryRegionKind::FlashRo | MemoryRegionKind::Peripheral
            ) {
                return Err(McuError::new(
                    ErrorCode::Unauthorized,
                    FailureStage::PreWriteCheck,
                    format!(
                        "Variable '{}' is in {:?} region; direct Watch write is blocked.",
                        var.qualified_name, var.region_kind
                    ),
                    false,
                    "Use safe SVD tools for peripherals; Flash cannot be written directly.",
                ));
            }

            let bytes = encode_scalar_bytes(st, new_value)?;
            if bytes.len() == 4 && addr % 4 == 0 {
                let word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                s.probe.write_memory_u32(addr, word).await?;
            } else {
                // Read-modify-write covering aligned 32-bit word(s) for 8/16-bit or unaligned RAM writes.
                let mut i = 0usize;
                while i < bytes.len() {
                    let cur = addr + i as u64;
                    let word_addr = cur & !3;
                    let mut word_bytes = s.probe.read_memory_u32(word_addr).await?.to_le_bytes();
                    let off = (cur - word_addr) as usize;
                    let take = (4 - off).min(bytes.len() - i);
                    word_bytes[off..off + take].copy_from_slice(&bytes[i..i + take]);
                    s.probe
                        .write_memory_u32(word_addr, u32::from_le_bytes(word_bytes))
                        .await?;
                    i += take;
                }
            }
            s.probe.flush().await?;

            let rb = s.probe.read_memory_bytes(addr, bytes.len()).await?;
            let readback_val = decode_scalar_bytes(st, &rb).map(|d| d.as_f64());
            let raw_hex = match rb.len() {
                4 => format!("0x{:08x}", u32::from_le_bytes([rb[0], rb[1], rb[2], rb[3]])),
                2 => format!("0x{:04x}", u16::from_le_bytes([rb[0], rb[1]])),
                1 => format!("0x{:02x}", rb[0]),
                _ => "—".to_string(),
            };
            let resp = serde_json::json!({
                "variable": var.qualified_name,
                "name": var.name,
                "address": addr,
                "scalar_type": st,
                "new_value": new_value,
                "readback_value": readback_val,
                "raw_bytes": rb,
                "raw_hex": raw_hex,
            });
            (
                resp,
                s.probe_serial.clone(),
                s.symbols.artifact.build_id.clone(),
                s.machine.generation(),
                id,
            )
        };
        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: "local_user".into(),
            action: "debug.write_var".into(),
            session_id: Some(actual_sid),
            session_generation: Some(session_gen),
            probe_serial: Some(probe_serial),
            artifact_build_id: Some(build_id),
            details: resp.clone(),
            outcome: "ok".into(),
        });
        Ok(resp)
    }

    pub async fn debug_reset(&self, session_id: Option<&str>, halt: bool) -> McuResult<DebugSnapshot> {
        let (snap, probe_serial, build_id, session_gen) = {
            let mut inner = self.inner.lock().await;
            let id = Self::pick_session_id(&inner, session_id)?;
            let (probe_serial, build_id, new_gen) = {
                let s = inner.sessions.get_mut(&id).unwrap();
                if matches!(s.machine.state(), SessionState::Disconnected | SessionState::Flashing) {
                    return Err(McuError::new(
                        ErrorCode::SessionStale,
                        FailureStage::ProbeConnect,
                        format!("Cannot reset MCU in session state {:?}.", s.machine.state()),
                        false,
                        "Open an active debug session first.",
                    ));
                }
                let ps = s.probe_serial.clone();
                let bid = s.symbols.artifact.build_id.clone();
                // Unconditionally revoke tune authorization & bump generation BEFORE issuing reset.
                s.machine.begin_cpu_reset();
                s.identity = None;
                (ps, bid, s.machine.generation())
            };
            inner.session_generations.insert(id.clone(), new_gen);
            Self::revoke_session_or_probe_grants(&mut inner.grants, &id, &probe_serial);

            let s = inner.sessions.get_mut(&id).unwrap();
            let bps: Vec<u64> = s.breakpoints.iter().copied().collect();
            let snap = if halt {
                let regs = s.probe.reset_and_halt().await?;
                let warnings = Self::rearm_hw_breakpoints(s, &bps).await;
                s.machine.enter_halted_debug();
                let halt_call_count = s.probe.halt_call_count().await;
                let mut snap = Self::build_debug_snapshot(s, true, Some(regs), halt_call_count).await;
                snap.warnings = warnings;
                snap
            } else {
                // Best-effort pre-arm before reset so startup breakpoints survive SYSRESETREQ.
                for bp in &bps {
                    let _ = s.probe.set_hw_breakpoint(*bp).await;
                }
                s.probe.reset_and_run().await?;
                let warnings = Self::rearm_hw_breakpoints(s, &bps).await;
                let halted_now = s.probe.is_core_halted().await.map_err(|mut e| {
                    e.message = format!("MCU reset issued, but post-reset core state read failed: {}", e.message);
                    e
                })?;
                if halted_now {
                    let regs = s.probe.read_core_registers().await.map_err(|mut e| {
                        e.message = format!("MCU reset issued (core halted), but register read failed: {}", e.message);
                        e
                    })?;
                    s.machine.enter_halted_debug();
                    let halt_call_count = s.probe.halt_call_count().await;
                    let mut snap = Self::build_debug_snapshot(s, true, Some(regs), halt_call_count).await;
                    snap.warnings = warnings;
                    snap
                } else {
                    s.machine.exit_halted_debug();
                    if s.machine.state() == SessionState::Identified {
                        let _ = s.machine.enter_live_read_only();
                    }
                    let halt_call_count = s.probe.halt_call_count().await;
                    let mut snap = Self::build_debug_snapshot(s, false, None, halt_call_count).await;
                    snap.warnings = warnings;
                    snap
                }
            };
            (snap, probe_serial, build_id, new_gen)
        };
        self.append_audit(&AuditEntry {
            timestamp_ms: now_unix_ms(),
            actor: "local_user".into(),
            action: "debug.reset".into(),
            session_id: Some(snap.session_id.clone()),
            session_generation: Some(session_gen),
            probe_serial: Some(probe_serial),
            artifact_build_id: Some(build_id),
            details: serde_json::json!({ "halt": halt, "pc": snap.pc, "warnings": &snap.warnings }),
            outcome: "ok".into(),
        });
        Ok(snap)
    }

    pub async fn debug_continue(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let mut warnings = Vec::new();
        let was_halted = s.probe.is_core_halted().await?;
        if was_halted {
            let r = s.probe.read_core_registers().await?;
            let pc = (r.pc & !1) as u64;
            warnings.extend(Self::step_off_breakpoint_if_needed(s, pc).await);
        }
        s.probe.continue_core().await?;
        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            s.machine.enter_halted_debug();
            Some(s.probe.read_core_registers().await?)
        } else {
            s.machine.exit_halted_debug();
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        let mut snap = Self::build_debug_snapshot(s, halted, regs, halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_step(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let cur_regs = if s.probe.is_core_halted().await? {
            s.probe.read_core_registers().await?
        } else {
            s.probe.halt_core().await?
        };
        let cur_pc = (cur_regs.pc & !1) as u64;
        let (regs, warnings) = Self::step_one_instruction(s, cur_pc).await?;
        s.machine.enter_halted_debug();
        let halt_call_count = s.probe.halt_call_count().await;
        let mut snap = Self::build_debug_snapshot(s, true, Some(regs), halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_step_in(
        &self,
        session_id: Option<&str>,
        source_level: bool,
    ) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let mut regs = if s.probe.is_core_halted().await? {
            s.probe.read_core_registers().await?
        } else {
            s.probe.halt_core().await?
        };
        s.machine.enter_halted_debug();
        let mut warnings = Vec::new();

        if !source_level {
            let cur_pc = (regs.pc & !1) as u64;
            let (nr, w) = Self::step_one_instruction(s, cur_pc).await?;
            regs = nr;
            warnings.extend(w);
        } else {
            let start_pc = (regs.pc & !1) as u64;
            let start_key = s
                .symbols
                .resolve_address_to_line(start_pc)
                .filter(|l| l.line > 0)
                .map(|l| (l.file, l.line));
            let start_sym = s.symbols.resolve_address_to_frame(0, start_pc).symbol;
            for _ in 0..128 {
                let cur_pc = (regs.pc & !1) as u64;
                let (nr, w) = Self::step_one_instruction(s, cur_pc).await?;
                regs = nr;
                warnings.extend(w);
                let new_pc = (regs.pc & !1) as u64;
                if start_key.is_none() || s.breakpoints.contains(&new_pc) {
                    break;
                }
                let cur_key = s
                    .symbols
                    .resolve_address_to_line(new_pc)
                    .filter(|l| l.line > 0)
                    .map(|l| (l.file, l.line));
                if let Some(ref k) = cur_key {
                    if Some(k) != start_key.as_ref() {
                        break;
                    }
                } else {
                    let new_sym = s.symbols.resolve_address_to_frame(0, new_pc).symbol;
                    if new_sym != start_sym {
                        break;
                    }
                }
            }
        }

        let halt_call_count = s.probe.halt_call_count().await;
        let mut snap = Self::build_debug_snapshot(s, true, Some(regs), halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_step_over(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let mut regs = if s.probe.is_core_halted().await? {
            s.probe.read_core_registers().await?
        } else {
            s.probe.halt_core().await?
        };
        s.machine.enter_halted_debug();
        let mut warnings = Vec::new();

        let start_pc = (regs.pc & !1) as u64;
        let start_key = s
            .symbols
            .resolve_address_to_line(start_pc)
            .filter(|l| l.line > 0)
            .map(|l| (l.file, l.line));
        let start_sym = s.symbols.resolve_address_to_frame(0, start_pc).symbol;
        let mut still_halted = true;

        for _ in 0..128 {
            let cur_pc = (regs.pc & !1) as u64;
            let bytes = s.probe.read_memory_bytes(cur_pc, 4).await.unwrap_or_default();
            let insn = mcu_symbols::disasm::decode_thumb_instruction(cur_pc, &bytes, None);

            if let Some(ref ins) = insn {
                if ins.is_call {
                    let next_addr = cur_pc.saturating_add(ins.size as u64);
                    let (halted, maybe_regs, w) =
                        Self::run_with_temp_breakpoint(s, next_addr, Duration::from_millis(2500)).await?;
                    warnings.extend(w);
                    if !halted {
                        still_halted = false;
                        break;
                    }
                    if let Some(nr) = maybe_regs {
                        regs = nr;
                    }
                } else {
                    let (nr, w) = Self::step_one_instruction(s, cur_pc).await?;
                    regs = nr;
                    warnings.extend(w);
                }
            } else {
                let (nr, w) = Self::step_one_instruction(s, cur_pc).await?;
                regs = nr;
                warnings.extend(w);
            }

            let new_pc = (regs.pc & !1) as u64;
            if start_key.is_none() || s.breakpoints.contains(&new_pc) {
                break;
            }
            let new_key = s
                .symbols
                .resolve_address_to_line(new_pc)
                .filter(|l| l.line > 0)
                .map(|l| (l.file, l.line));
            if let Some(ref k) = new_key {
                if Some(k) != start_key.as_ref() {
                    break;
                }
            } else {
                let new_sym = s.symbols.resolve_address_to_frame(0, new_pc).symbol;
                if new_sym != start_sym {
                    break;
                }
            }
        }

        if still_halted {
            s.machine.enter_halted_debug();
        } else {
            s.machine.exit_halted_debug();
        }
        let halt_call_count = s.probe.halt_call_count().await;
        let final_regs = if still_halted { Some(regs) } else { None };
        let mut snap = Self::build_debug_snapshot(s, still_halted, final_regs, halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_step_out(&self, session_id: Option<&str>) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let regs = if s.probe.is_core_halted().await? {
            s.probe.read_core_registers().await?
        } else {
            s.probe.halt_core().await?
        };
        s.machine.enter_halted_debug();

        let snap_now = Self::build_debug_snapshot(s, true, Some(regs.clone()), 0).await;
        let cur_pc = (regs.pc & !1) as u64;
        let ret_addr = snap_now
            .call_stack
            .get(1)
            .map(|f| f.pc & !1)
            .filter(|&a| a != 0 && a != cur_pc && (a & 0xFFFF_FFE0) != 0xFFFF_FFE0)
            .or_else(|| {
                let lr = (regs.lr & !1) as u64;
                if lr != 0 && lr != cur_pc && (lr & 0xFFFF_FFE0) != 0xFFFF_FFE0 {
                    Some(lr)
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                McuError::new(
                    ErrorCode::InvalidInput,
                    FailureStage::ProbeConnect,
                    "Cannot step out of top stack frame (no valid return address).",
                    false,
                    "Use Step Over or Continue instead.",
                )
            })?;

        let (halted, maybe_regs, warnings) =
            Self::run_with_temp_breakpoint(s, ret_addr, Duration::from_millis(2000)).await?;
        if halted {
            s.machine.enter_halted_debug();
        } else {
            s.machine.exit_halted_debug();
        }
        let halt_call_count = s.probe.halt_call_count().await;
        let mut snap = Self::build_debug_snapshot(s, halted, maybe_regs, halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_run_to_line(
        &self,
        session_id: Option<&str>,
        file: &str,
        line: u32,
    ) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let resolved = s.symbols.resolve_line_to_address(file, line).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::SymbolResolve,
                format!("No executable DWARF line mapping found for {file}:{line}."),
                false,
                "Ensure firmware is compiled with -g debug info and the cursor line contains executable code.",
            )
        })?;
        if !s.probe.is_core_halted().await? {
            let _ = s.probe.halt_core().await?;
        }
        s.machine.enter_halted_debug();

        let (halted, maybe_regs, warnings) =
            Self::run_with_temp_breakpoint(s, resolved.address, Duration::from_millis(5000)).await?;
        if halted {
            s.machine.enter_halted_debug();
        } else {
            s.machine.exit_halted_debug();
        }
        let halt_call_count = s.probe.halt_call_count().await;
        let mut snap = Self::build_debug_snapshot(s, halted, maybe_regs, halt_call_count).await;
        snap.warnings = warnings;
        Ok(snap)
    }

    pub async fn debug_set_breakpoint(&self, session_id: Option<&str>, address: u64) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let aligned = address & !1;
        s.probe.set_hw_breakpoint(aligned).await?;
        s.breakpoints.insert(aligned);
        let frame = s.symbols.resolve_address_to_frame(0, aligned);
        s.breakpoint_meta.insert(
            aligned,
            BreakpointInfo {
                address: aligned,
                file: frame.file,
                line: frame.line,
                requested_line: frame.line,
                symbol: frame.symbol,
                enabled: true,
            },
        );
        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            Some(s.probe.read_core_registers().await?)
        } else {
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, halted, regs, halt_call_count).await)
    }

    pub async fn debug_clear_breakpoint(&self, session_id: Option<&str>, address: u64) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let aligned = address & !1;
        s.probe.clear_hw_breakpoint(aligned).await?;
        s.breakpoints.remove(&aligned);
        s.breakpoint_meta.remove(&aligned);
        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            Some(s.probe.read_core_registers().await?)
        } else {
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, halted, regs, halt_call_count).await)
    }

    pub async fn debug_set_source_breakpoint(
        &self,
        session_id: Option<&str>,
        file: &str,
        line: u32,
    ) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let resolved = s.symbols.resolve_line_to_address(file, line).ok_or_else(|| {
            McuError::new(
                ErrorCode::NotFound,
                FailureStage::SymbolResolve,
                format!("No executable DWARF line mapping found for {file}:{line}."),
                false,
                "Ensure firmware is compiled with -g debug info and line contains executable code.",
            )
        })?;
        let aligned = resolved.address & !1;
        s.probe.set_hw_breakpoint(aligned).await?;
        s.breakpoints.insert(aligned);
        let frame = s.symbols.resolve_address_to_frame(0, aligned);
        s.breakpoint_meta.insert(
            aligned,
            BreakpointInfo {
                address: aligned,
                file: Some(resolved.file),
                line: Some(resolved.line),
                requested_line: Some(resolved.requested_line),
                symbol: frame.symbol,
                enabled: true,
            },
        );
        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            Some(s.probe.read_core_registers().await?)
        } else {
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, halted, regs, halt_call_count).await)
    }

    pub async fn debug_clear_source_breakpoint(
        &self,
        session_id: Option<&str>,
        file: &str,
        line: u32,
    ) -> McuResult<DebugSnapshot> {
        let mut inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get_mut(&id).unwrap();
        let q_norm = mcu_symbols::line::normalize_source_path(file);
        let q_base = mcu_symbols::line::source_basename(&q_norm);

        let matched_addr = s
            .breakpoint_meta
            .iter()
            .find(|(_, m)| {
                let Some(ref mf) = m.file else { return false };
                let mn = mcu_symbols::line::normalize_source_path(mf);
                let mb = mcu_symbols::line::source_basename(&mn);
                let path_match = mn == q_norm
                    || mn.ends_with(&format!("/{q_norm}"))
                    || q_norm.ends_with(&format!("/{mn}"))
                    || mb == q_base;
                path_match && (m.line == Some(line) || m.requested_line == Some(line))
            })
            .map(|(&addr, _)| addr)
            .or_else(|| s.symbols.resolve_line_to_address(file, line).map(|r| r.address & !1));

        if let Some(addr) = matched_addr {
            let _ = s.probe.clear_hw_breakpoint(addr).await;
            s.breakpoints.remove(&addr);
            s.breakpoint_meta.remove(&addr);
        }

        let halted = s.probe.is_core_halted().await?;
        let regs = if halted {
            Some(s.probe.read_core_registers().await?)
        } else {
            None
        };
        let halt_call_count = s.probe.halt_call_count().await;
        Ok(Self::build_debug_snapshot(s, halted, regs, halt_call_count).await)
    }

    pub async fn debug_disassemble(
        &self,
        session_id: Option<&str>,
        address: Option<u64>,
        count: usize,
    ) -> McuResult<DisasmResponse> {
        let count = count.clamp(1, 256);
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        let halted = s.probe.is_core_halted().await?;
        let cur_pc = if halted {
            Some((s.probe.read_core_registers().await?.pc & !1) as u64)
        } else {
            None
        };
        let base = address
            .map(|a| a & !1)
            .or(cur_pc)
            .or_else(|| s.symbols.functions.first().map(|f| f.address))
            .unwrap_or(0x0800_0000);
        let bytes = s.probe.read_memory_bytes(base, count * 4).await?;
        let instructions = mcu_symbols::disasm::disassemble_bytes(base, &bytes, count, &s.symbols);
        Ok(DisasmResponse {
            base_address: base,
            pc: cur_pc,
            instructions,
        })
    }

    pub async fn debug_read_memory(
        &self,
        session_id: Option<&str>,
        address: u64,
        length: usize,
    ) -> McuResult<MemoryDumpResponse> {
        let length = length.clamp(1, 4096);
        let inner = self.inner.lock().await;
        let id = Self::pick_session_id(&inner, session_id)?;
        let s = inner.sessions.get(&id).unwrap();
        let bytes = s.probe.read_memory_bytes(address, length).await?;
        let (region_kind, region_name, _) =
            mcu_symbols::elf::find_region_for(&s.symbols.regions, address, length as u64);
        Ok(MemoryDumpResponse {
            address,
            length: bytes.len(),
            bytes,
            region_name,
            region_kind,
        })
    }
}

pub fn default_scalar_decode(st: ScalarType, word: u32) -> f64 {
    decode_scalar_bytes(st, &word.to_le_bytes())
        .map(|d| d.as_f64())
        .unwrap_or(0.0)
}

#[cfg(test)]
mod stage0_tests {
    use super::*;
    use mcu_engine::model::{GrantOperation, GrantStatus};
    use mcu_probe::SimProbeBackend;
    use mcu_symbols::test_elf::{build_demo_elf, DemoCompiler};

    #[tokio::test]
    async fn close_session_revokes_grants_and_bumps_generation() {
        let elf = build_demo_elf(DemoCompiler::Gcc, [0x5A; 16], true);
        let (sim1, _) = SimProbeBackend::new("sim-stage0", [0x5A; 16], false);
        let svc = StudioService::new(None);
        let opened = svc
            .open_live_session_from_bytes(
                Box::new(sim1),
                &elf,
                "stage0.elf".into(),
                "STM32H723VGTx",
                WhitelistConfig::default(),
                Some("stage0-test-sid".into()),
            )
            .await
            .expect("open sim session");
        let old_gen = opened.generation;

        {
            let mut inner = svc.inner.lock().await;
            inner.grants.insert(
                "grant-stage0".into(),
                AuthorizationGrant {
                    grant_id: "grant-stage0".into(),
                    requested_by: "test".into(),
                    session_id: opened.session_id.clone(),
                    session_generation: old_gen,
                    probe_serial: opened.probe_serial.clone(),
                    artifact_build_id: opened.artifact_build_id.clone(),
                    operation: GrantOperation::RegisterWrite {
                        svd_path: "demo.svd".into(),
                        svd_sha256: "deadbeef".into(),
                        peripheral: "GPIOA".into(),
                        register: "ODR".into(),
                        address: 0x5802_0014,
                        value: 1,
                        mask: 1,
                    },
                    status: GrantStatus::Approved,
                    created_at_ms: now_unix_ms(),
                    expires_at_ms: now_unix_ms() + 60_000,
                    approved_by: Some("local_user".into()),
                    decided_at_ms: Some(now_unix_ms()),
                },
            );
        }

        svc.close_session(Some(&opened.session_id))
            .await
            .expect("close session");

        {
            let inner = svc.inner.lock().await;
            let g = inner.grants.get("grant-stage0").expect("grant present");
            assert_eq!(g.status, GrantStatus::Revoked);
            let stored_gen = inner
                .session_generations
                .get(&opened.session_id)
                .copied()
                .unwrap_or(0);
            assert!(stored_gen > old_gen);
        }

        let (sim2, _) = SimProbeBackend::new("sim-stage0", [0x5A; 16], false);
        let reopened = svc
            .open_live_session_from_bytes(
                Box::new(sim2),
                &elf,
                "stage0.elf".into(),
                "STM32H723VGTx",
                WhitelistConfig::default(),
                Some("stage0-test-sid".into()),
            )
            .await
            .expect("reopen sim session");
        assert!(reopened.generation > old_gen);
    }
}
