import { $, activateTab, api, el, logEvent, setBottomPanelOpen, state } from "../core/state";

let traceActive = false;
let traceTimer: number | null = null;
let traceNextSeq = 0;

function readTraceConfig(): any {
  const coreMhz = Number.parseFloat($("traceCoreClk")?.value || "480");
  const swoKhz = Number.parseFloat($("traceSwoBaud")?.value || "2000");
  const mode = $("traceMode")?.value || "uart";
  const dsTrace = state.targetOptions?.debug?.driver_setup?.trace;
  return {
    core_clock_hz: Math.round((Number.isFinite(coreMhz) && coreMhz > 0 ? coreMhz : 480) * 1_000_000),
    swo_baud_hz: Math.round((Number.isFinite(swoKhz) && swoKhz > 0 ? swoKhz : 2000) * 1_000),
    mode,
    itm_enable_mask: dsTrace?.itm_enable_mask ?? 0xFFFFFFFF,
    itm_privilege_mask: dsTrace?.itm_privilege_mask ?? 0,
    timestamps_enable: Boolean(dsTrace?.timestamps_enable),
    pc_sampling_enable: Boolean(dsTrace?.pc_sampling_enable),
    trace_events_mask: dsTrace?.trace_events_mask ?? 0,
  };
}

export function syncTraceConfigFromDriverSetup(): void {
  const t = state.targetOptions?.debug?.driver_setup?.trace;
  if (!t) return;
  if ($("traceCoreClk") && t.core_clock_mhz) $("traceCoreClk").value = String(t.core_clock_mhz);
  if ($("traceSwoBaud") && t.swo_clock_mhz) {
    const mhz = Number.parseFloat(t.swo_clock_mhz);
    if (Number.isFinite(mhz) && mhz > 0) $("traceSwoBaud").value = String(Math.round(mhz * 1000));
  }
  if ($("traceMode") && t.trace_port) {
    $("traceMode").value = String(t.trace_port).includes("manchester") ? "manchester" : "uart";
  }
}

export function stopTracePolling(): void {
  if (traceTimer !== null) {
    window.clearInterval(traceTimer);
    traceTimer = null;
  }
  traceActive = false;
  const btn = $("traceToggleBtn");
  if (btn) btn.textContent = "▶ 启动 Trace";
}

export async function pollTraceOnce(): Promise<void> {
  const portRaw = $("tracePortFilter")?.value.trim() || "";
  const portNum = portRaw === "" ? undefined : Number.parseInt(portRaw, 10);
  const { json } = await api("/api/trace/poll", {
    method: "POST",
    body: JSON.stringify({
      session_id: state.activeSession?.session_id || undefined,
      after_seq: traceNextSeq,
      port_filter: Number.isFinite(portNum) ? portNum : undefined,
      limit: 200,
    }),
  });
  if (!json.ok || !json.data) return;
  const d = json.data;
  if (typeof d.next_seq === "number" && d.next_seq > traceNextSeq) traceNextSeq = d.next_seq;
  if (d.status) {
    $("traceStats").textContent = `${d.status.active ? "capturing" : "idle"} · ${d.status.total_bytes}B · ${d.status.total_packets} pkt${d.status.overflow_count ? ` · ovf=${d.status.overflow_count}` : ""}`;
  }
  const consoleEl = $("traceItmConsole");
  if (consoleEl && typeof d.itm_text === "string") {
    consoleEl.textContent = d.itm_text;
    consoleEl.scrollTop = consoleEl.scrollHeight;
  }
  const tbody = $("tracePacketBody");
  if (tbody && Array.isArray(d.events) && d.events.length) {
    for (const ev of d.events) {
      tbody.appendChild(el("tr", {}, [
        el("td", { text: String(ev.seq) }),
        el("td", { text: ev.kind }),
        el("td", { text: ev.port != null ? String(ev.port) : "—" }),
        el("td", { text: ev.text || ev.raw_hex || "" }),
      ]));
    }
    while (tbody.children.length > 300) {
      tbody.removeChild(tbody.firstChild!);
    }
  }
}

export async function startTrace(): Promise<void> {
  if (!state.activeSession) {
    logEvent("Trace requires an active Live Debug session.", "error");
    return;
  }
  const config = readTraceConfig();
  const { json } = await api("/api/trace/start", {
    method: "POST",
    body: JSON.stringify({
      session_id: state.activeSession.session_id,
      config,
    }),
  });
  if (!json.ok) {
    logEvent(`Trace start failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  traceActive = true;
  $("traceToggleBtn").textContent = "■ 停止 Trace";
  setBottomPanelOpen(true);
  activateTab("btab-trace");
  if (traceTimer === null) {
    traceTimer = window.setInterval(pollTraceOnce, 250);
  }
  await pollTraceOnce();
  logEvent(`SWO/ITM Trace started (${config.mode}, ${config.swo_baud_hz} Hz).`, "ok");
}

export async function stopTrace(): Promise<void> {
  if (state.activeSession) {
    await api("/api/trace/stop", {
      method: "POST",
      body: JSON.stringify({ session_id: state.activeSession.session_id }),
    });
  }
  stopTracePolling();
  logEvent("SWO/ITM Trace stopped.");
}

export async function clearTrace(): Promise<void> {
  if (state.activeSession) {
    await api("/api/trace/clear", {
      method: "POST",
      body: JSON.stringify({ session_id: state.activeSession.session_id }),
    });
  }
  traceNextSeq = 0;
  if ($("traceItmConsole")) $("traceItmConsole").textContent = "";
  if ($("tracePacketBody")) $("tracePacketBody").replaceChildren();
  if ($("traceStats")) $("traceStats").textContent = `${traceActive ? "capturing" : "idle"} · 0B · 0 pkt`;
}

export function initTraceEvents(): void {
  $("traceToggleBtn")?.addEventListener("click", () => (traceActive ? stopTrace() : startTrace()));
  $("traceClearBtn")?.addEventListener("click", clearTrace);
}
