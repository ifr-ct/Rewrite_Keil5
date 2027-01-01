import { $, PALETTE, STUDIO_TOKEN, api, el, logEvent, state } from "../core/state";
import type { WatchVar } from "../core/types";
import { scheduleSaveWorkspaceMemory } from "../core/workspaceMemory";
import { markTabSaving, resetProjectConfigTracking, unmarkTabSaving } from "../editor/externalSync";
import { getSelectedExpressionForScope } from "../editor/monaco";
import { SCOPE_TAB_PATH, openScopeTab } from "../editor/tabs";
import { inspectProject } from "../project/project";

interface ScopeChannel {
  id: string;
  name: string;
  qualified_name: string;
  source_file?: string | null;
  address: number | null;
  scalar_type?: string | null;
  type_name?: string | null;
  unit: string;
  color: string;
  enabled: boolean;
  status: "bound" | "missing" | "type_changed" | "passive";
  note?: string | null;
}

const scopeState = {
  connected: false,
  source: "serial",
  tabOpen: false,
  recording: false,
  recordStartedMs: 0,
  recordTimer: 0,
  generation: 1,
  channels: [] as ScopeChannel[],
  droppedChunks: 0,
  syncErrors: 0,
  ws: null as WebSocket | null,
  axon: null as any,
  elfPath: "",
  axonFingerprint: null as number | null,
  symOffset: 0,
  symHasMore: false,
  symChecked: new Map<string, any>(),
  symItems: [] as any[],
};

function currentElfPath(): string {
  return scopeState.elfPath || state.elfPath || state.activeTarget?.artifact_candidates?.[0] || "";
}

function nextColor(idx: number): string {
  return PALETTE[idx % PALETTE.length];
}

function pushSlotsToAxon(): void {
  if (!scopeState.axon) return;
  const activeNames = scopeState.channels.filter((c) => c.enabled).map((c) => c.name);
  scopeState.axon.setSlots(activeNames, scopeState.generation);
}

async function syncChannelsToBackend(): Promise<void> {
  const { json } = await api("/api/telemetry/channels", {
    method: "POST",
    body: JSON.stringify({
      channels: scopeState.channels.map((c) => ({
        id: c.id,
        name: c.name,
        qualified_name: c.qualified_name,
        source_file: c.source_file || undefined,
        address: c.address ?? undefined,
        scalar_type: c.scalar_type || undefined,
        type_name: c.type_name || undefined,
        unit: c.unit || "",
        color: c.color,
        enabled: c.enabled,
        status: c.status,
        note: c.note || undefined,
      })),
    }),
  });
  if (json.ok) {
    if (typeof json.data?.generation === "number") {
      scopeState.generation = json.data.generation;
    }
    pushSlotsToAxon();
  }
}

function addResolvedChannel(v: {
  name: string;
  qualified_name?: string;
  source_file?: string | null;
  address?: number | null;
  scalar_type?: string | null;
  type_name?: string | null;
  unit?: string;
  status?: ScopeChannel["status"];
}): boolean {
  const qName = v.qualified_name || v.name;
  const existing = scopeState.channels.find((c) => c.qualified_name === qName);
  if (existing) {
    existing.enabled = true;
    logEvent(`示波器已存在通道 '${qName}'，已高亮定位。`, "info");
    renderChannelList();
    pushSlotsToAxon();
    return false;
  }
  scopeState.channels.push({
    id: qName,
    name: v.name,
    qualified_name: qName,
    source_file: v.source_file || null,
    address: v.address ?? null,
    scalar_type: v.scalar_type || null,
    type_name: v.type_name || null,
    unit: v.unit || "",
    color: nextColor(scopeState.channels.length),
    enabled: true,
    status: v.status || (v.address != null ? "bound" : "passive"),
  });
  void syncChannelsToBackend();
  renderChannelList();
  return true;
}

export async function addSelectedVarToScope(): Promise<void> {
  const expr = getSelectedExpressionForScope();
  if (!expr) {
    logEvent("请先在编辑器中选中或定位变量名再添加到示波器。", "error");
    return;
  }
  const elf = currentElfPath();
  if (!elf) {
    addResolvedChannel({ name: expr, qualified_name: expr, status: "passive" });
    logEvent(`无 ELF：已按被动通道添加 '${expr}'`, "info");
    return;
  }
  const activeTab = state.openTabs.find((t) => t.path === state.activeTabPath && t.kind !== "scope");
  const { status, json } = await api("/api/symbols/resolve", {
    method: "POST",
    body: JSON.stringify({
      elf_path: elf,
      query: expr,
      source_file: activeTab?.path || undefined,
    }),
  });
  if (status === 409 && json.error?.details?.candidates?.length) {
    showDisambigDialog(json.error.details.candidates, activeTab?.path || null);
    return;
  }
  if (!json.ok || !json.data) {
    logEvent(`添加到示波器失败 (${expr}): ${json.error?.message || "未找到"}`, "error");
    return;
  }
  const d = json.data;
  addResolvedChannel({
    name: d.name,
    qualified_name: d.qualified_name,
    source_file: d.compilation_unit || activeTab?.path || null,
    address: d.address ?? null,
    scalar_type: d.scalar_type || null,
    type_name: d.type_name || null,
    status: d.address != null ? "bound" : "missing",
  });
  logEvent(`已添加到示波器: ${d.qualified_name}`, "ok");
}

export function addWatchVarToScope(w: WatchVar): void {
  const qName = w.path || w.name;
  addResolvedChannel({
    name: w.name,
    qualified_name: qName,
    address: w.address ?? null,
    scalar_type: w.scalar_type || null,
    type_name: w.type_name || null,
    status: w.address != null ? "bound" : "passive",
  });
  logEvent(`已从 Watch 添加到示波器: ${qName}`, "ok");
}

function showDisambigDialog(candidates: any[], sourceFile: string | null): void {
  const dlg = $("scopeDisambigDialog") as HTMLDialogElement | null;
  const list = $("scopeDisambigList");
  if (!dlg || !list) return;
  list.replaceChildren();
  for (const c of candidates) {
    const addr = c.address != null ? `0x${c.address.toString(16).toUpperCase()}` : "none";
    list.appendChild(
      el("button", {
        type: "button",
        class: "btn btn-xs",
        style: "text-align:left;justify-content:flex-start",
        text: `${c.qualified_name}  [${c.scalar_type || c.type_name || "?"} @ ${addr}]`,
        onclick: () => {
          addResolvedChannel({
            name: c.name || c.qualified_name,
            qualified_name: c.qualified_name,
            source_file: c.compilation_unit || sourceFile,
            address: c.address ?? null,
            scalar_type: c.scalar_type || null,
            type_name: c.type_name || null,
            status: c.address != null ? "bound" : "missing",
          });
          dlg.close();
        },
      }),
    );
  }
  dlg.showModal();
}

export async function rebindScopeChannelsForElf(elfPath: string): Promise<void> {
  if (!elfPath) return;
  scopeState.elfPath = elfPath;
  const info = $("scopeElfInfo");
  if (info) info.textContent = elfPath.split(/[\\/]/).pop() || elfPath;
  if (scopeState.channels.length === 0) return;

  const { json } = await api("/api/telemetry/channels/rebind", {
    method: "POST",
    body: JSON.stringify({ elf_path: elfPath }),
  });
  if (!json.ok) return;
  scopeState.axonFingerprint = json.data?.axon_fingerprint ?? null;
  const fpText = scopeState.axonFingerprint != null
    ? ` · FP=0x${scopeState.axonFingerprint.toString(16).toUpperCase().padStart(8, "0")}`
    : "";
  if (info) info.textContent = `${elfPath.split(/[\\/]/).pop() || elfPath}${fpText}`;

  scopeState.channels = json.data?.channels || [];
  renderChannelList();
  pushSlotsToAxon();
}

export async function loadScopeSymbols(reset = true): Promise<void> {
  const elf = currentElfPath();
  const info = $("scopeElfInfo");
  if (!elf) {
    if (info) info.textContent = "未选择固件（可点右上加载 AXF）";
    return;
  }
  if (reset) {
    scopeState.symOffset = 0;
    scopeState.symItems = [];
  }
  const filter = ($("scopeSymSearch") as HTMLInputElement | null)?.value.trim() || "";
  const { json } = await api("/api/symbols", {
    method: "POST",
    body: JSON.stringify({
      elf_path: elf,
      filter,
      ram_only: true,
      scalar32_only: false,
      offset: scopeState.symOffset,
      limit: 100,
    }),
  });
  if (!json.ok) {
    if (info) info.textContent = `解析失败: ${json.error?.message || "error"}`;
    return;
  }
  const d = json.data;
  scopeState.axonFingerprint = d.artifact?.axon_fingerprint ?? null;
  const fpText = scopeState.axonFingerprint != null
    ? ` · FP=0x${scopeState.axonFingerprint.toString(16).toUpperCase().padStart(8, "0")}`
    : "";
  if (info) {
    info.textContent = `${elf.split(/[\\/]/).pop() || elf} (${d.matched}/${d.total})${fpText}`;
  }
  scopeState.symItems = reset ? (d.variables || []) : scopeState.symItems.concat(d.variables || []);
  scopeState.symOffset = scopeState.symItems.length;
  scopeState.symHasMore = Boolean(d.has_more);
  const moreBtn = $("scopeSymLoadMoreBtn");
  if (moreBtn) moreBtn.hidden = !scopeState.symHasMore;
  renderSymTree();
}

function renderSymTreeRow(container: HTMLElement, item: any, depth: number, prefix: string): void {
  const key = item.path || item.qualified_name || item.name;
  const row = el("div", { class: "scope-tree-row", style: `padding-inline-start:${4 + depth * 12}px` });
  const isComposite = Boolean(item.has_children && item.type_id != null && item.address != null);
  const expandedBox = el("div", { hidden: true });

  if (isComposite) {
    const expBtn = el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "▸",
      style: "padding:0 3px",
      onclick: async () => {
        if (!expandedBox.hidden) {
          expandedBox.hidden = true;
          expBtn.textContent = "▸";
          return;
        }
        expandedBox.hidden = false;
        expBtn.textContent = "▾";
        if (expandedBox.childElementCount === 0) {
          const { json } = await api("/api/symbols/members", {
            method: "POST",
            body: JSON.stringify({
              elf_path: currentElfPath(),
              type_id: item.type_id,
              base_address: item.address,
              prefix: key,
              deref: false,
            }),
          });
          if (json.ok && Array.isArray(json.data?.members)) {
            for (const m of json.data.members) {
              renderSymTreeRow(expandedBox, m, depth + 1, key);
            }
          }
        }
      },
    });
    row.appendChild(expBtn);
  } else {
    const chk = el("input", {
      type: "checkbox",
      onchange: (e: Event) => {
        if ((e.target as HTMLInputElement).checked) {
          scopeState.symChecked.set(key, {
            name: item.path || item.name,
            qualified_name: key,
            source_file: item.compilation_unit || null,
            address: item.address ?? null,
            scalar_type: item.scalar_type || null,
            type_name: item.type_name || null,
          });
        } else {
          scopeState.symChecked.delete(key);
        }
      },
    }) as HTMLInputElement;
    chk.checked = scopeState.symChecked.has(key);
    row.appendChild(chk);
  }
  const typeLabel = item.scalar_type || item.type_name || (prefix ? "" : "struct");
  row.appendChild(el("span", { text: item.name, title: key }));
  row.appendChild(el("span", { class: "muted small", style: "margin-inline-start:auto", text: String(typeLabel) }));
  container.appendChild(row);
  if (isComposite) container.appendChild(expandedBox);
}

function renderSymTree(): void {
  const tree = $("scopeSymTree");
  if (!tree) return;
  tree.replaceChildren();
  for (const item of scopeState.symItems) {
    renderSymTreeRow(tree, item, 0, "");
  }
}

function renderChannelList(): void {
  const list = $("scopeChannelList");
  if (!list) return;
  list.replaceChildren();
  scopeState.channels.forEach((ch, idx) => {
    const badgeCls = ch.status === "bound" ? "ok" : ch.status === "missing" ? "err" : ch.status === "type_changed" ? "warn" : "";
    const badgeText = ch.status === "bound" ? "OK" : ch.status === "missing" ? "缺" : ch.status === "type_changed" ? "改" : "被";
    const chk = el("input", {
      type: "checkbox",
      onchange: (e: Event) => {
        ch.enabled = (e.target as HTMLInputElement).checked;
        void syncChannelsToBackend();
      },
    }) as HTMLInputElement;
    chk.checked = ch.enabled;
    list.appendChild(
      el("div", { class: "scope-ch-row", title: ch.note || ch.qualified_name }, [
        el("span", { class: "muted mono", text: `${idx}` }),
        el("span", { class: "scope-swatch", style: `background:${ch.color}` }),
        chk,
        el("span", {
          text: ch.name.includes("::") ? ch.name.split("::").pop()! : ch.name,
          style: "overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1",
        }),
        el("span", { class: `scope-badge ${badgeCls}`, text: badgeText }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "×",
          onclick: () => {
            scopeState.channels.splice(idx, 1);
            void syncChannelsToBackend();
            renderChannelList();
          },
        }),
      ]),
    );
  });
}

async function refreshSerialPorts(): Promise<void> {
  const sel = $("scopePortSelect") as HTMLSelectElement | null;
  if (!sel) return;
  const { json } = await api("/api/telemetry/ports");
  sel.replaceChildren();
  const ports = json.ok ? (json.data?.ports || []) : [];
  if (!ports.length) {
    sel.appendChild(el("option", { value: "", text: "(无可用串口)" }));
    return;
  }
  for (const p of ports) {
    sel.appendChild(el("option", { value: p.name, text: `${p.name} - ${p.description}` }));
  }
}

function openStatusWs(): void {
  if (scopeState.ws) {
    try { scopeState.ws.close(); } catch { /* ignore */ }
    scopeState.ws = null;
  }
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${proto}//${window.location.host}/api/telemetry/ws?token=${encodeURIComponent(STUDIO_TOKEN)}`);
  ws.binaryType = "arraybuffer";
  scopeState.ws = ws;
  ws.onmessage = (ev) => {
    if (ev.data instanceof ArrayBuffer) {
      if (scopeState.tabOpen && scopeState.axon) {
        scopeState.axon._parsePackets(new Uint8Array(ev.data));
      }
      return;
    }
    try {
      const msg = JSON.parse(String(ev.data));
      if (msg.type === "stats") {
        scopeState.droppedChunks = msg.dropped_chunks || 0;
        scopeState.syncErrors = msg.sync_errors || 0;
        updateConnStatus();
      } else if (msg.type === "status" && msg.status) {
        scopeState.connected = Boolean(msg.status.connected);
        scopeState.recording = Boolean(msg.status.recording);
        if (typeof msg.status.generation === "number") scopeState.generation = msg.status.generation;
        updateConnStatus();
      } else if (msg.type === "blackbox_triggered") {
        logEvent(`故障黑匣子已触发并保存: ${msg.path}`, "ok");
      } else if (msg.type === "disconnected") {
        scopeState.connected = false;
        updateConnStatus(msg.reason || "已断开");
        logEvent(`示波器数据中断: ${msg.reason || "disconnected"}`, "error");
      }
    } catch { /* ignore */ }
  };
}

function updateConnStatus(override?: string, isError = false): void {
  const st = $("scopeConnStatus");
  const btn = $("scopeConnectBtn") as HTMLButtonElement | null;
  if (btn) btn.textContent = scopeState.connected ? "断开" : "连接";
  if (st) {
    const label = override || (scopeState.connected ? `已连接 (${scopeState.source})` : "未连接");
    st.textContent = isError ? label : `${label} · 丢帧 ${scopeState.droppedChunks} · 同步错 ${scopeState.syncErrors}`;
    st.style.color = isError ? "var(--err)" : "";
  }
  const recBtn = $("scopeRecordBtn") as HTMLButtonElement | null;
  if (recBtn) {
    recBtn.textContent = scopeState.recording ? "■ 停止录制" : "● 录制 CSV";
    recBtn.disabled = !scopeState.connected && !scopeState.recording;
    recBtn.title = scopeState.recording
      ? "停止录制 CSV"
      : (scopeState.connected ? "开始录制 CSV" : "请先连接数据源后再录制 CSV");
  }
}

let scopeChannelsRatio = 0.38;

function syncScopePaneLayout(): void {
  const chPane = $("scopeChannelsPane") as HTMLElement | null;
  const symPane = $("scopeSymbolsPane") as HTMLElement | null;
  const splitter = $("scopePaneSplitter") as HTMLElement | null;
  const chBtn = $("scopeChannelsToggle") as HTMLButtonElement | null;
  const symBtn = $("scopeSymbolsToggle") as HTMLButtonElement | null;
  if (!chPane || !symPane) return;

  const cOpen = chPane.dataset.open !== "false";
  const sOpen = symPane.dataset.open !== "false";

  if (chBtn) {
    chBtn.setAttribute("aria-expanded", String(cOpen));
    const chev = chBtn.querySelector(".git-chevron");
    if (chev) chev.textContent = cOpen ? "▾" : "▸";
  }
  if (symBtn) {
    symBtn.setAttribute("aria-expanded", String(sOpen));
    const chev = symBtn.querySelector(".git-chevron");
    if (chev) chev.textContent = sOpen ? "▾" : "▸";
  }

  if (cOpen && sOpen) {
    if (splitter) splitter.hidden = false;
    chPane.style.flex = `${scopeChannelsRatio} 1 0`;
    symPane.style.flex = `${(1 - scopeChannelsRatio).toFixed(4)} 1 0`;
  } else {
    if (splitter) splitter.hidden = true;
    chPane.style.flex = "";
    symPane.style.flex = "";
  }
}

function syncScopeExtensionsUi(ax: any = scopeState.axon): void {
  const ext = ax?.getExtensions?.() || { xy: false, fft: false, math: false, stats: false, trigger: false };
  const menu = $("scopeExtMenu");
  if (menu) {
    (menu.querySelectorAll("input[data-scope-ext]") as NodeListOf<HTMLInputElement>).forEach((cb) => {
      const key = cb.dataset.scopeExt;
      if (key && key in ext) cb.checked = Boolean(ext[key]);
    });
  }
  const enabledCount = ["xy", "fft", "math", "stats", "trigger"].filter((k) => Boolean(ext[k])).length;
  const extBtn = $("scopeExtBtn");
  if (extBtn) extBtn.textContent = enabledCount > 0 ? `高级功能 (${enabledCount}/5) ▾` : "高级功能 ▾";
  ax?._syncTrigBadge?.();
}

function applyScopeExtensionChange(patch: Record<string, boolean>): void {
  const ax = ensureAxonInstance();
  if (!ax) return;
  ax.setExtensions?.(patch);
  const page = ax.activePage?.();
  if (page) {
    if (patch.xy === false && page.coordMode === "xy") {
      ax.updatePageSetting?.({ coordMode: "yt" });
    }
    if (patch.fft === false && page.fft?.enabled) {
      ax.updateFft?.({ enabled: false });
    }
    if (patch.stats === false && page.statsEnabled) {
      ax.updatePageSetting?.({ statsEnabled: false });
    }
    if (patch.math === false && page.mathChannels?.length) {
      for (const mc of [...page.mathChannels]) {
        ax.removeMathChannel?.(mc.id);
      }
    }
    if (patch.trigger === false && page.trigger?.enabled) {
      ax.updateTrigger?.({ enabled: false });
    }
  }
  syncScopeExtensionsUi(ax);
}

async function toggleDemoTelemetry(): Promise<void> {
  if (scopeState.connected && scopeState.source === "demo") {
    await disconnectTelemetry();
    logEvent("已停止演示波形信号", "ok");
    return;
  }
  if (scopeState.connected) {
    await disconnectTelemetry();
  }
  if (scopeState.channels.length === 0) {
    const names = ["target_rpm", "actual_rpm", "current_a", "duty_pct"];
    scopeState.channels = names.map((name, i) => ({
      id: `demo_${name}`,
      name,
      qualified_name: name,
      address: null,
      scalar_type: "f32",
      type_name: "float",
      unit: "",
      color: nextColor(i),
      enabled: true,
      status: "passive",
    }));
    renderChannelList();
  }
  const channel_count = Math.max(1, scopeState.channels.filter((c) => c.enabled).length);
  try {
    const { json } = await api("/api/telemetry/connect", {
      method: "POST",
      body: JSON.stringify({ source: "demo", mode: "justfloat", channel_count }),
    });
    if (!json.ok) {
      const errMsg = json.error?.message || "未知错误";
      updateConnStatus(`演示波形启动失败: ${errMsg}`, true);
      logEvent(`演示波形启动失败: ${errMsg}`, "error");
      return;
    }
    scopeState.connected = true;
    scopeState.source = "demo";
    if (typeof json.data?.generation === "number") scopeState.generation = json.data.generation;
    updateConnStatus("已连接 (demo)");
    openScopeTab();
    const ax = ensureAxonInstance();
    if (ax) {
      clearAxonBuffers();
      pushSlotsToAxon();
      ax.updatePageSetting?.({ dynamicY: true });
    }
    openStatusWs();
    logEvent("已开启演示波形信号 (Demo)", "ok");
  } catch (err) {
    const errMsg = String(err);
    updateConnStatus(`演示波形异常: ${errMsg}`, true);
    logEvent(`演示波形异常: ${errMsg}`, "error");
  }
}

function ensureAxonInstance(): any {
  if (scopeState.axon) return scopeState.axon;
  if (typeof window.AxonScopeManager !== "function") {
    logEvent("AxonScopeManager 未加载。", "error");
    return null;
  }
  scopeState.axon = new window.AxonScopeManager({
    host: $("scope-plot"),
    tabsHost: $("scope-page-tabs"),
    sidebarEl: $("scope-value-sidebar"),
    sidebarListEl: $("scope-value-list"),
    sidebarToggleBtn: $("scopeSidebarToggleBtn"),
    recToggleBtn: null,
    trigBadgeBtn: $("scopeTrigBadgeBtn"),
    emptyEl: $("scope-empty"),
    menuEl: $("scope-context-menu"),
    token: STUDIO_TOKEN,
    isStandalone: false,
    onAction: (action: string, payload?: any) => {
      if (action === "toggle-demo") {
        $("scope-context-menu")?.classList.add("hidden");
        void toggleDemoTelemetry();
      } else if (action === "toast" && payload) {
        logEvent(String(payload), "ok");
      } else if (action === "export-scope-csv" && typeof payload?.fallback === "function") {
        payload.fallback();
      }
    },
  });
  scopeState.axon.renderPageTabs?.();
  syncScopeExtensionsUi(scopeState.axon);
  return scopeState.axon;
}

async function disconnectTelemetry(): Promise<void> {
  if (scopeState.recording) {
    await api("/api/telemetry/record/stop", { method: "POST", body: "{}" });
    scopeState.recording = false;
    if (scopeState.recordTimer) { window.clearInterval(scopeState.recordTimer); scopeState.recordTimer = 0; }
    const ri = $("scopeRecordInfo");
    if (ri) ri.textContent = "";
  }
  if (scopeState.connected) {
    await api("/api/telemetry/disconnect", { method: "POST", body: "{}" });
    scopeState.connected = false;
  }
  if (scopeState.ws) {
    try { scopeState.ws.close(); } catch { /* ignore */ }
    scopeState.ws = null;
  }
  updateConnStatus();
}

function clearAxonBuffers(): void {
  const ax = scopeState.axon;
  if (!ax) return;
  if (ax.buffers && typeof ax.buffers.entries === "function") {
    for (const [pageId, b] of ax.buffers.entries()) {
      try {
        const page = Array.isArray(ax.pages) ? ax.pages.find((p: any) => p.id === pageId) : null;
        const paths =
          typeof ax.allChannelPaths === "function" && page
            ? ax.allChannelPaths(page)
            : (ax.slots || []);
        b?.clear?.();
        b?.ensureChannels?.(paths);
      } catch { /* ignore */ }
    }
  }
  try { ax.latestValues?.clear?.(); } catch { /* ignore */ }
  try { ax.triggerRuntime?.clear?.(); } catch { /* ignore */ }
  try { ax._mathRuntime?.clear?.(); } catch { /* ignore */ }
  ax.viewX = null;
  try { ax.laneY?.clear?.(); } catch { /* ignore */ }
  ax.dirty = true;
}

function releaseAxonPlots(): void {
  const ax = scopeState.axon;
  if (!ax) return;
  ax.renderEnabled = false;
  ax.stageFocused = false;
  try { ax.stopStream?.(); } catch { /* ignore */ }
  if (ax.rafId) {
    window.cancelAnimationFrame(ax.rafId);
    ax.rafId = 0;
  }
  if (Array.isArray(ax.plots)) {
    for (const u of ax.plots) {
      try { u?.destroy?.(); } catch { /* ignore */ }
    }
    ax.plots = [];
  }
  ax.laneEls = [];
  if (ax.fftPlot) {
    try { ax.fftPlot.destroy(); } catch { /* ignore */ }
    ax.fftPlot = null;
  }
  clearAxonBuffers();
  const plotHost = document.getElementById("scope-plot");
  if (plotHost) plotHost.replaceChildren();
  const valueList = document.getElementById("scope-value-list");
  if (valueList) valueList.replaceChildren();
}

export function initScope(): void {
  const chPane = $("scopeChannelsPane") as HTMLElement | null;
  const symPane = $("scopeSymbolsPane") as HTMLElement | null;
  $("scopeChannelsToggle")?.addEventListener("click", () => {
    if (!chPane) return;
    chPane.dataset.open = chPane.dataset.open === "false" ? "true" : "false";
    syncScopePaneLayout();
  });
  $("scopeSymbolsToggle")?.addEventListener("click", () => {
    if (!symPane) return;
    symPane.dataset.open = symPane.dataset.open === "false" ? "true" : "false";
    syncScopePaneLayout();
  });
  const scopeSplitter = $("scopePaneSplitter") as HTMLElement | null;
  const scopePanesHost = $("scopeSidebarPanes") as HTMLElement | null;
  if (scopeSplitter && scopePanesHost) {
    let dragging = false;
    scopeSplitter.addEventListener("pointerdown", (e: PointerEvent) => {
      dragging = true;
      scopeSplitter.classList.add("dragging");
      scopeSplitter.setPointerCapture?.(e.pointerId);
      e.preventDefault();
    });
    scopeSplitter.addEventListener("pointermove", (e: PointerEvent) => {
      if (!dragging) return;
      const rect = scopePanesHost.getBoundingClientRect();
      if (rect.height < 120) return;
      const raw = (e.clientY - rect.top) / rect.height;
      scopeChannelsRatio = Math.max(0.18, Math.min(0.82, raw));
      syncScopePaneLayout();
    });
    const endDrag = () => {
      if (!dragging) return;
      dragging = false;
      scopeSplitter.classList.remove("dragging");
    };
    scopeSplitter.addEventListener("pointerup", endDrag);
    scopeSplitter.addEventListener("pointercancel", endDrag);
  }
  syncScopePaneLayout();
  updateConnStatus();

  const extBtn = $("scopeExtBtn");
  const extMenu = $("scopeExtMenu");
  extBtn?.addEventListener("click", (e: MouseEvent) => {
    e.stopPropagation();
    if (!extMenu) return;
    const willOpen = extMenu.hidden;
    extMenu.hidden = !willOpen;
    if (willOpen) syncScopeExtensionsUi();
  });
  extMenu?.addEventListener("click", (e: MouseEvent) => e.stopPropagation());
  (extMenu?.querySelectorAll("input[data-scope-ext]") as NodeListOf<HTMLInputElement> | undefined)?.forEach((cb) => {
    cb.addEventListener("change", () => {
      const key = cb.dataset.scopeExt;
      if (key) applyScopeExtensionChange({ [key]: cb.checked });
    });
  });
  $("scopeExtAllOnBtn")?.addEventListener("click", () => {
    applyScopeExtensionChange({ xy: true, fft: true, math: true, stats: true, trigger: true });
  });
  $("scopeExtAllOffBtn")?.addEventListener("click", () => {
    applyScopeExtensionChange({ xy: false, fft: false, math: false, stats: false, trigger: false });
  });
  document.addEventListener("click", () => {
    if (extMenu && !extMenu.hidden) extMenu.hidden = true;
  });
  document.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Escape" && extMenu && !extMenu.hidden) extMenu.hidden = true;
  });

  window.__mcuOnAddToScope = () => {
    void addSelectedVarToScope();
  };
  window.__mcuOnScopeTabShown = () => {
    scopeState.tabOpen = true;
    const ax = ensureAxonInstance();
    if (!ax) return;
    syncScopeExtensionsUi(ax);
    pushSlotsToAxon();
    ax._renderRightSidebar?.();
    ax.renderEnabled = true;
    ax.stageFocused = true;
    ax.dirty = true;
    if (!ax.plots?.length) ax._rebuildPlots?.();
    ax._resizePlotsToHost?.();
    if (!ax.rafId && typeof ax._tick === "function") {
      ax.rafId = window.requestAnimationFrame(ax._tick);
    }
  };
  window.__mcuOnScopeTabHidden = () => {
    if (!scopeState.axon) return;
    scopeState.axon.renderEnabled = false;
    scopeState.axon.stageFocused = false;
  };
  window.__mcuOnScopeTabClosed = () => {
    scopeState.tabOpen = false;
    releaseAxonPlots();
    void disconnectTelemetry();
  };
  window.__mcuOnScopeThemeChange = () => {
    scopeState.axon?.refreshTheme?.();
  };

  $("scopeOpenWorkbenchBtn")?.addEventListener("click", () => {
    openScopeTab();
    ensureAxonInstance();
    void loadScopeSymbols(true);
  });
  const udpBindInput = $("scopeUdpBind") as HTMLInputElement | null;
  const udpRemoteInput = $("scopeUdpRemote") as HTMLInputElement | null;
  try {
    const savedBind = localStorage.getItem("mcu-scope-udp-bind");
    const savedRemote = localStorage.getItem("mcu-scope-udp-remote");
    if (udpBindInput && savedBind) udpBindInput.value = savedBind;
    if (udpRemoteInput && savedRemote) udpRemoteInput.value = savedRemote;
  } catch { /* ignore */ }
  const saveUdpPrefs = () => {
    try {
      if (udpBindInput) localStorage.setItem("mcu-scope-udp-bind", udpBindInput.value.trim());
      if (udpRemoteInput) localStorage.setItem("mcu-scope-udp-remote", udpRemoteInput.value.trim());
    } catch { /* ignore */ }
    scheduleSaveWorkspaceMemory();
  };
  udpBindInput?.addEventListener("input", saveUdpPrefs);
  udpBindInput?.addEventListener("change", saveUdpPrefs);
  udpRemoteInput?.addEventListener("input", saveUdpPrefs);
  udpRemoteInput?.addEventListener("change", saveUdpPrefs);

  $("scopeSourceSelect")?.addEventListener("change", (e: Event) => {
    const val = (e.target as HTMLSelectElement).value;
    const isUdp = val === "udp";
    const serialRow = $("scopeSerialRow");
    const udpRow = $("scopeUdpRow");
    if (serialRow) serialRow.hidden = isUdp;
    if (udpRow) udpRow.hidden = !isUdp;
    if (scopeState.connected) {
      void disconnectTelemetry();
    }
    if (!isUdp) void refreshSerialPorts();
  });
  void refreshSerialPorts();
  $("scopeRefreshPortsBtn")?.addEventListener("click", () => void refreshSerialPorts());
  $("scopeConnectBtn")?.addEventListener("click", async () => {
    if (scopeState.connected) {
      await disconnectTelemetry();
      return;
    }
    const connectBtn = $("scopeConnectBtn") as HTMLButtonElement | null;
    const sel = ($("scopeSourceSelect") as HTMLSelectElement).value;
    const isUdp = sel === "udp";
    const source = isUdp ? "udp" : "serial";
    const mode = "axon_active";
    const port = !isUdp ? (($("scopePortSelect") as HTMLSelectElement).value || undefined) : undefined;
    const baud = Number(($("scopeBaudSelect") as HTMLSelectElement).value) || 921600;
    const udp_bind = isUdp ? (($("scopeUdpBind") as HTMLInputElement)?.value.trim() || "0.0.0.0:0") : undefined;
    const udp_remote = isUdp ? (($("scopeUdpRemote") as HTMLInputElement)?.value.trim() || undefined) : undefined;
    const channel_count = Math.max(1, scopeState.channels.filter((c) => c.enabled).length);
    scopeState.source = source;

    if (connectBtn) {
      connectBtn.disabled = true;
      connectBtn.textContent = "连接中…";
    }
    updateConnStatus("正在连接…");
    try {
      const { json } = await api("/api/telemetry/connect", {
        method: "POST",
        body: JSON.stringify({ source, port, baud, mode, channel_count, udp_bind, udp_remote }),
      });
      if (!json.ok) {
        const errMsg = json.error?.message || "未知错误";
        updateConnStatus(`连接失败: ${errMsg}`, true);
        logEvent(`示波器连接失败: ${errMsg}`, "error");
        return;
      }
      scopeState.connected = true;
      if (typeof json.data?.generation === "number") scopeState.generation = json.data.generation;
      const realBind = json.data?.udp_bind || udp_bind;
      const detail = isUdp
        ? ` ${realBind}${udp_remote ? ` -> ${udp_remote}` : ""}`
        : port ? ` ${port}` : "";
      updateConnStatus(`已连接 (${source}${detail})`);
      openScopeTab();
      const ax = ensureAxonInstance();
      if (ax) {
        clearAxonBuffers();
        pushSlotsToAxon();
      }
      openStatusWs();
      if (isUdp) scheduleSaveWorkspaceMemory();
      logEvent(`示波器已连接 (${source}${detail})`, "ok");

      if (scopeState.channels.some((c) => c.enabled && c.address != null)) {
        await syncChannelsToBackend();
        const { json: pushJson } = await api("/api/telemetry/config/push", {
          method: "POST",
          body: JSON.stringify({
            elf_path: currentElfPath() || undefined,
            fingerprint: scopeState.axonFingerprint ?? undefined,
          }),
        });
        if (pushJson.ok) {
          if (typeof pushJson.data?.generation === "number") {
            scopeState.generation = pushJson.data.generation;
            pushSlotsToAxon();
          }
          const fpHex = `0x${(pushJson.data?.fingerprint ?? 0).toString(16).toUpperCase().padStart(8, "0")}`;
          updateConnStatus(`已下发 ${pushJson.data.channel_count} 通道 · FP=${fpHex}`);
          logEvent(`已自动下发 Axon 配置帧 (${pushJson.data.bytes_sent}B, FP=${fpHex})`, "ok");
        } else {
          const msg = pushJson.error?.message || "error";
          updateConnStatus(`配置下发失败: ${msg}`, true);
          logEvent(`连接已建立，但自动下发配置失败: ${msg}`, "error");
        }
      }
    } catch (err) {
      const errMsg = String(err);
      updateConnStatus(`连接异常: ${errMsg}`, true);
      logEvent(`示波器连接异常: ${errMsg}`, "error");
    } finally {
      if (connectBtn) {
        connectBtn.disabled = false;
        connectBtn.textContent = scopeState.connected ? "断开" : "连接";
      }
    }
  });

  $("scopePushConfigBtn")?.addEventListener("click", async () => {
    await syncChannelsToBackend();
    const { json } = await api("/api/telemetry/config/push", {
      method: "POST",
      body: JSON.stringify({
        elf_path: currentElfPath() || undefined,
        fingerprint: scopeState.axonFingerprint ?? undefined,
      }),
    });
    if (json.ok) {
      if (typeof json.data?.generation === "number") {
        scopeState.generation = json.data.generation;
        pushSlotsToAxon();
      }
      const fpHex = `0x${(json.data?.fingerprint ?? 0).toString(16).toUpperCase().padStart(8, "0")}`;
      updateConnStatus(`已下发 ${json.data.channel_count} 通道 · FP=${fpHex} (${json.data.bytes_sent}B)`);
      logEvent(`已下发 Axon 配置帧 (${json.data.bytes_sent}B, FP=${fpHex})`, "ok");
    } else {
      const msg = json.error?.message || "error";
      updateConnStatus(`下发失败: ${msg}`, true);
      logEvent(`下发 Axon 配置失败: ${msg}`, "error");
    }
  });
  $("scopeClearChBtn")?.addEventListener("click", () => {
    scopeState.channels = [];
    void syncChannelsToBackend();
    renderChannelList();
  });
  $("scopeLoadElfBtn")?.addEventListener("click", async () => {
    const { json } = await api("/api/dialog/open", {
      method: "POST",
      body: JSON.stringify({ kind: "elf", initial_dir: state.project?.base_dir || undefined }),
    });
    if (json.ok && !json.data?.cancelled && json.data?.path) {
      scopeState.elfPath = json.data.path;
      await loadScopeSymbols(true);
      await rebindScopeChannelsForElf(json.data.path);
    }
  });
  $("scopeSymSearchBtn")?.addEventListener("click", () => void loadScopeSymbols(true));
  $("scopeSymSearch")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") void loadScopeSymbols(true);
  });
  $("scopeSymLoadMoreBtn")?.addEventListener("click", () => void loadScopeSymbols(false));
  $("scopeAddCheckedBtn")?.addEventListener("click", () => {
    let added = 0;
    for (const v of scopeState.symChecked.values()) {
      if (addResolvedChannel(v)) added++;
    }
    scopeState.symChecked.clear();
    renderSymTree();
    logEvent(`已批量添加 ${added} 个变量到示波器`, "ok");
  });

  $("scopePauseBtn")?.addEventListener("click", () => {
    scopeState.axon?.toggleFreeze?.();
  });
  $("scopeAutoYBtn")?.addEventListener("click", () => {
    scopeState.axon?.autoFitYOnce?.();
  });
  $("scopeResetViewBtn")?.addEventListener("click", () => {
    scopeState.axon?.resetActiveView?.();
  });
  $("scopeTrigBadgeBtn")?.addEventListener("click", () => {
    scopeState.axon?.armTrigger?.();
  });
  $("scopeRecordBtn")?.addEventListener("click", async () => {
    if (!scopeState.recording) {
      if (!scopeState.connected) return;
      const { json } = await api("/api/telemetry/record/start", { method: "POST", body: "{}" });
      if (json.ok) {
        scopeState.recording = true;
        scopeState.recordStartedMs = Date.now();
        if (scopeState.recordTimer) window.clearInterval(scopeState.recordTimer);
        scopeState.recordTimer = window.setInterval(() => {
          const ri = $("scopeRecordInfo");
          if (ri) ri.textContent = `REC ${((Date.now() - scopeState.recordStartedMs) / 1000).toFixed(1)}s`;
        }, 200);
        updateConnStatus();
        logEvent(`开始录制 CSV: ${json.data.path}`, "ok");
      } else {
        logEvent(`录制 CSV 失败: ${json.error?.message || "未知错误"}`, "error");
      }
    } else {
      const { json } = await api("/api/telemetry/record/stop", { method: "POST", body: "{}" });
      scopeState.recording = false;
      if (scopeState.recordTimer) { window.clearInterval(scopeState.recordTimer); scopeState.recordTimer = 0; }
      $("scopeRecordInfo").textContent = "";
      updateConnStatus();
      if (json.ok && json.data?.path) {
        logEvent(`录制完成: ${json.data.path} (${json.data.samples} 帧)`, "ok");
      }
    }
  });
  $("scopeBlackboxArmBtn")?.addEventListener("click", async () => {
    const { json } = await api("/api/telemetry/blackbox/arm", {
      method: "POST",
      body: JSON.stringify({ channel_index: 0, slope: "rising", threshold: 500 }),
    });
    if (json.ok) logEvent("故障黑匣子已布防", "ok");
  });
  $("scopeBlackboxDumpBtn")?.addEventListener("click", async () => {
    const { json } = await api("/api/telemetry/blackbox/dump", { method: "POST", body: "{}" });
    if (json.ok) logEvent(`黑匣子已导出: ${json.data.path}`, "ok");
  });

  // Axon C99 Firmware SDK Generator & One-Click Installer
  let sdkInstallDir = "";
  let sdkRamRegions: Array<{ name: string; start: number; end: number }> = [];
  let sdkPreviewFiles: Record<string, string> = {};
  let sdkActiveFile = "examples/axon_example_freertos.c";
  let sdkPreviewTimer = 0;

  const fmtHex32 = (n: number) => `0x${(n >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
  const parseHexOrDec = (raw: string): number | null => {
    const s = raw.trim();
    if (!s) return null;
    const v = /^0x/i.test(s) ? parseInt(s, 16) : parseInt(s, 10);
    return Number.isFinite(v) && v >= 0 && v <= 0xffffffff ? v : null;
  };

  const collectSdkOptions = () => ({
    port: ($("scopeSdkPort") as HTMLSelectElement)?.value || "bare_metal",
    header: (($("scopeSdkHeader") as HTMLInputElement)?.value || "AA55").trim(),
    max_channels: Number(($("scopeSdkMaxCh") as HTMLInputElement)?.value) || 12,
    frame_timeout_ms: Number(($("scopeSdkTimeout") as HTMLInputElement)?.value) || 500,
    rx_ring_size: Number(($("scopeSdkRing") as HTMLSelectElement)?.value) || 256,
    ram_regions: sdkRamRegions,
    include_justfloat: Boolean(($("scopeSdkJustFloat") as HTMLInputElement)?.checked),
    enable_cmd_reset: Boolean(($("scopeSdkCmdReset") as HTMLInputElement)?.checked),
    allow_zero_fingerprint: Boolean(($("scopeSdkZeroFp") as HTMLInputElement)?.checked),
    strict_alignment: Boolean(($("scopeSdkStrictAlign") as HTMLInputElement)?.checked),
  });

  const renderSdkPreview = () => {
    const pre = $("scopeSdkPreviewCode");
    if (pre) pre.textContent = sdkPreviewFiles[sdkActiveFile] || "// 暂无预览内容";
    document.querySelectorAll(".sdk-tab-btn").forEach((btn) => {
      const f = (btn as HTMLElement).dataset.sdkFile || "";
      btn.classList.toggle("is-active", f === sdkActiveFile);
    });
  };

  const refreshSdkPreview = async () => {
    const st = $("scopeSdkStatus");
    const { json } = await api("/api/telemetry/sdk/preview", {
      method: "POST",
      body: JSON.stringify({ options: collectSdkOptions() }),
    });
    if (json.ok && json.data?.files) {
      sdkPreviewFiles = json.data.files;
      renderSdkPreview();
      if (st && st.dataset.err === "1") {
        st.textContent = "仅写入 Middlewares/AxonTelemetry/，不修改 main.c 或中断文件。";
        st.style.color = "";
        st.dataset.err = "0";
      }
    } else if (st) {
      st.textContent = `参数错误: ${json.error?.message || "无效参数"}`;
      st.style.color = "var(--err)";
      st.dataset.err = "1";
    }
  };

  const scheduleSdkPreview = () => {
    if (sdkPreviewTimer) window.clearTimeout(sdkPreviewTimer);
    sdkPreviewTimer = window.setTimeout(() => void refreshSdkPreview(), 180);
  };

  const renderSdkRamRows = () => {
    const host = $("scopeSdkRamList");
    if (!host) return;
    host.replaceChildren();
    sdkRamRegions.forEach((reg, idx) => {
      const nameInput = el("input", { type: "text", value: reg.name, title: "区域名" }) as HTMLInputElement;
      const startInput = el("input", { type: "text", value: fmtHex32(reg.start), title: "起始地址 (包含)" }) as HTMLInputElement;
      const endInput = el("input", { type: "text", value: fmtHex32(reg.end), title: "结束地址 (不包含)" }) as HTMLInputElement;
      nameInput.addEventListener("input", () => { reg.name = nameInput.value; scheduleSdkPreview(); });
      startInput.addEventListener("change", () => {
        const v = parseHexOrDec(startInput.value);
        if (v !== null) { reg.start = v; scheduleSdkPreview(); }
      });
      endInput.addEventListener("change", () => {
        const v = parseHexOrDec(endInput.value);
        if (v !== null) { reg.end = v; scheduleSdkPreview(); }
      });
      const delBtn = el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "×",
        title: "删除区域",
        onclick: () => {
          if (sdkRamRegions.length <= 1) return;
          sdkRamRegions.splice(idx, 1);
          renderSdkRamRows();
          scheduleSdkPreview();
        },
      });
      host.appendChild(el("div", { class: "sdk-ram-row" }, [nameInput, startInput, endInput, delBtn]));
    });
  };

  $("scopeSdkBtn")?.addEventListener("click", async () => {
    const dlg = $("scopeSdkDialog") as HTMLDialogElement | null;
    if (!dlg) return;
    if (!dlg.open) dlg.showModal();
    const info = $("scopeSdkDetectInfo");
    const st = $("scopeSdkStatus");
    if (info) info.textContent = "正在探测当前工程与板级信息…";
    if (st) {
      st.textContent = "仅写入 Middlewares/AxonTelemetry/，不修改 main.c 或中断文件。";
      st.style.color = "";
      st.dataset.err = "0";
    }
    const { json } = await api("/api/telemetry/sdk/detect", {
      method: "POST",
      body: JSON.stringify({
        project_path: state.project?.project_path || undefined,
        target_name: state.activeTarget?.name || undefined,
        elf_path: currentElfPath() || undefined,
      }),
    });
    if (!json.ok) {
      if (info) info.textContent = `探测失败: ${json.error?.message || "未知错误"}`;
      return;
    }
    const d = json.data;
    sdkInstallDir = d.install_dir || "";
    const opts = d.options;
    ($("scopeSdkPort") as HTMLSelectElement).value = opts.port || "bare_metal";
    ($("scopeSdkHeader") as HTMLInputElement).value = opts.header || "AA55";
    ($("scopeSdkMaxCh") as HTMLInputElement).value = String(opts.max_channels ?? 12);
    ($("scopeSdkTimeout") as HTMLInputElement).value = String(opts.frame_timeout_ms ?? 500);
    ($("scopeSdkRing") as HTMLSelectElement).value = String(opts.rx_ring_size ?? 256);
    ($("scopeSdkJustFloat") as HTMLInputElement).checked = Boolean(opts.include_justfloat);
    ($("scopeSdkCmdReset") as HTMLInputElement).checked = Boolean(opts.enable_cmd_reset);
    ($("scopeSdkZeroFp") as HTMLInputElement).checked = Boolean(opts.allow_zero_fingerprint);
    ($("scopeSdkStrictAlign") as HTMLInputElement).checked = Boolean(opts.strict_alignment);
    sdkRamRegions = Array.isArray(opts.ram_regions) ? opts.ram_regions : [];
    renderSdkRamRows();

    sdkActiveFile = opts.port === "freertos"
      ? "examples/axon_example_freertos.c"
      : "examples/axon_example_baremetal.c";

    if (info) {
      const chip = d.device ? `芯片: ${d.device}` : "未绑定芯片";
      const installed = d.already_installed ? " · 已安装(可覆盖升级)" : "";
      info.textContent = `${chip} · ${d.detection_reason}${installed}${sdkInstallDir ? ` · 目标: ${sdkInstallDir}` : ""}`;
    }
    await refreshSdkPreview();
  });

  [
    "scopeSdkPort",
    "scopeSdkHeader",
    "scopeSdkMaxCh",
    "scopeSdkTimeout",
    "scopeSdkRing",
    "scopeSdkJustFloat",
    "scopeSdkCmdReset",
    "scopeSdkZeroFp",
    "scopeSdkStrictAlign",
  ].forEach((id) => {
    $(id)?.addEventListener("change", scheduleSdkPreview);
    $(id)?.addEventListener("input", scheduleSdkPreview);
  });

  $("scopeSdkAddRamBtn")?.addEventListener("click", () => {
    sdkRamRegions.push({ name: `RAM_${sdkRamRegions.length}`, start: 0x24000000, end: 0x24080000 });
    renderSdkRamRows();
    scheduleSdkPreview();
  });

  document.querySelectorAll(".sdk-tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      sdkActiveFile = (btn as HTMLElement).dataset.sdkFile || "axon_config.h";
      renderSdkPreview();
    });
  });

  $("scopeSdkCopyBtn")?.addEventListener("click", async () => {
    const txt = sdkPreviewFiles[sdkActiveFile] || "";
    if (!txt) return;
    try {
      await navigator.clipboard.writeText(txt);
      const st = $("scopeSdkStatus");
      if (st) { st.textContent = `已复制 ${sdkActiveFile}`; st.style.color = "var(--ok)"; }
    } catch {
      logEvent("剪贴板不可用，请手动选中复制。", "error");
    }
  });

  const closeSdkDlg = () => ($("scopeSdkDialog") as HTMLDialogElement | null)?.close();
  $("scopeSdkCloseBtn")?.addEventListener("click", closeSdkDlg);
  $("scopeSdkCloseTopBtn")?.addEventListener("click", closeSdkDlg);

  $("scopeSdkInstallBtn")?.addEventListener("click", async () => {
    const projPath = state.project?.project_path || "";
    const st = $("scopeSdkStatus");
    const btn = $("scopeSdkInstallBtn") as HTMLButtonElement | null;
    if (btn) btn.disabled = true;
    if (projPath) markTabSaving(projPath);
    try {
      const { json } = await api("/api/telemetry/sdk/install", {
        method: "POST",
        body: JSON.stringify({
          project_path: projPath || undefined,
          target_name: state.activeTarget?.name || undefined,
          install_dir: sdkInstallDir || undefined,
          options: collectSdkOptions(),
          register_in_project: true,
        }),
      });
      if (!json.ok) {
        const msg = json.error?.message || "安装失败";
        if (st) { st.textContent = msg; st.style.color = "var(--err)"; st.dataset.err = "1"; }
        logEvent(`Axon SDK 添加失败: ${msg}`, "error");
        return;
      }
      resetProjectConfigTracking();
      const d = json.data;
      const msg = `已写入 ${d.files_written?.length || 0} 个文件到 ${d.install_dir}`
        + (d.uvprojx_updated ? " · 已注册 .uvprojx (AxonTelemetry 组 + AlwaysBuild + IncludePath)" : "");
      if (st) { st.textContent = msg; st.style.color = "var(--ok)"; st.dataset.err = "0"; }
      logEvent(msg, "ok");
      if (projPath && d.uvprojx_updated) {
        await inspectProject(projPath, state.activeTarget?.name);
      }
    } finally {
      if (projPath) unmarkTabSaving(projPath);
      if (btn) btn.disabled = false;
    }
  });

  // Restore Axon keyboard shortcuts while the oscilloscope tab is active.
  window.addEventListener("keydown", (e: KeyboardEvent) => {
    if (!scopeState.tabOpen || state.activeTabPath !== SCOPE_TAB_PATH) return;
    const wb = document.getElementById("scopeWorkbench");
    if (!wb || wb.hidden) return;
    if (document.querySelector("dialog[open]")) return;
    if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    const tgt = e.target as HTMLElement | null;
    if (
      tgt
      && (tgt.tagName === "INPUT"
        || tgt.tagName === "TEXTAREA"
        || tgt.tagName === "SELECT"
        || tgt.isContentEditable)
    ) {
      return;
    }

    const ax = scopeState.axon;
    if (e.key === "/") {
      e.preventDefault();
      const sideBtn = document.querySelector('[data-side="side-scope"]') as HTMLElement | null;
      const sideView = document.getElementById("side-scope");
      if (sideView?.hidden || document.body.classList.contains("sidebar-hidden")) {
        sideBtn?.click();
      }
      if (symPane && symPane.dataset.open === "false") {
        symPane.dataset.open = "true";
        syncScopePaneLayout();
      }
      const search = document.getElementById("scopeSymSearch") as HTMLInputElement | null;
      search?.focus();
      search?.select();
      return;
    }
    if (!ax) return;
    if (e.code === "Space" || e.key === " ") {
      e.preventDefault();
      ax.toggleFreeze?.();
      return;
    }
    const k = e.key.toLowerCase();
    if (k === "r") {
      e.preventDefault();
      ax.resetActiveView?.();
    } else if (k === "a") {
      e.preventDefault();
      ax.autoFitYOnce?.();
    } else if (k === "d") {
      e.preventDefault();
      const p = ax.activePage?.();
      if (p) ax.updatePageSetting?.({ dynamicY: !p.dynamicY });
    } else if (k === "c") {
      e.preventDefault();
      ax.clearActivePage?.();
    } else if (k === "t") {
      e.preventDefault();
      const p = ax.activePage?.();
      if (p?.trigger?.enabled) ax.armTrigger?.();
    }
  });
}
