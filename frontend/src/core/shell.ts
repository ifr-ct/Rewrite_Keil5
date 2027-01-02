import { syncFileIconColorScheme } from "./fileIcons";
import { $, activateTab, api, el, logEvent, setBottomPanelOpen, state } from "./state";
import { setMonacoDebugContext, syncEditorDecorations, syncMonacoTheme } from "../editor/monaco";
import { refreshDisassembly, refreshMemoryDump, resetLiveImpactPromptState, stopPolling, syncPeriodicDebugTimer, updateRunControls } from "../debug/live";
import { stopTracePolling } from "../debug/trace";
import { loadGitStatus } from "../project/project";
import { loadSvdTree } from "../debug/svd";
import { loadScopeSymbols } from "../scope/scope";
import { syncTerminalThemes } from "../terminal/terminal";

export function syncDebugModeUi(): void {
  const mode = state.debugStartMode === "halt" ? "halt" : "live";
  const active = Boolean(state.activeSession);
  const label = active ? "退出调试" : (mode === "halt" ? "停机调试" : "不停机调试");
  const title = active
    ? "退出调试 (Ctrl+F5)"
    : `开始调试 - ${mode === "halt" ? "停机调试" : "不停机调试"} (Ctrl+F5)`;
  if ($("debugLabel")) $("debugLabel").textContent = label;
  if ($("debugToggleBtn")) {
    $("debugToggleBtn").title = title;
    $("debugToggleBtn").setAttribute("aria-pressed", String(active));
  }
  const liveChk = $("debugModeLiveBtn")?.querySelector(".dbg-mode-check");
  const haltChk = $("debugModeHaltBtn")?.querySelector(".dbg-mode-check");
  if (liveChk) liveChk.textContent = mode === "live" ? "✓" : "";
  if (haltChk) haltChk.textContent = mode === "halt" ? "✓" : "";
  const sel = $("opt_live_debug_mode") as HTMLSelectElement | null;
  if (sel) sel.value = mode;
}

export function setDebugMode(active: boolean, session: any): void {
  const entering = active && !state.activeSession;
  state.activeSession = session || null;
  setMonacoDebugContext(active);
  document.body.dataset.debug = active ? "true" : "false";
  $("debugSidebar").hidden = !active;
  if (entering) {
    updateRunControls();
    document.body.classList.remove("debug-sidebar-open");
    activateTab("rtab-w1");
    $("dbgModeBadge").textContent = "连接中…";
  }
  syncDebugModeUi();
  if (!active) $("modeBadge").textContent = "EDIT";
  $("haltStatus").textContent = `Halt: ${session?.halt_call_count ?? 0}`;
  $("probeStatus").textContent = active ? `Probe: ${session.probe_serial}` : "Probe: —";
  if (session?.identity_source) {
    $("identityStatus").textContent = `ID: ${session.identity_source}`;
    $("identityStatus").hidden = false;
  } else {
    $("identityStatus").hidden = true;
  }
  if (!active) {
    stopPolling();
    stopTracePolling();
    resetLiveImpactPromptState();
    state.haltedPcLocation = null;
    state.lastDebugSnapshot = null;
    state.selectedFrameIndex = 0;
    state.expandedFrames = new Set([0]);
    state.editingWatch = null;
    state.prevRegisters = null;
    state.prevMemoryDump = null;
    state.boundBreakpoints = [];
    syncEditorDecorations();
  }
  syncPeriodicDebugTimer();
}

export function toggleBottomPanel(): void {
  const next = document.body.dataset.panelOpen === "false";
  setBottomPanelOpen(next);
}

export function toggleSidebar(show = !document.querySelector<HTMLElement>(".left-sidebar")!.offsetWidth): void {
  document.body.classList.toggle("sidebar-hidden", !show);
  document.body.classList.toggle("debug-sidebar-open", show);
}

export function initActivityBar(): void {
  document.querySelector(".center-area")!.addEventListener("pointerdown", () => {
    document.body.classList.remove("debug-sidebar-open");
  });
  document.querySelectorAll(".act-btn").forEach((btn) => {
    btn.addEventListener("click", (event) => {
      if (event.isTrusted && btn.classList.contains("active")) {
        toggleSidebar();
        return;
      }
      toggleSidebar(true);
      document.querySelectorAll(".act-btn").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      const target = (btn as HTMLElement).dataset.side;
      document.querySelectorAll(".side-view").forEach((v) => {
        (v as HTMLElement).hidden = v.id !== target;
      });
      if (target === "side-git") loadGitStatus();
      if (target === "side-svd") loadSvdTree();
      if (target === "side-scope") void loadScopeSymbols(true);
    });
  });
}

function initSplitter(kind: "sidebar" | "panel" | "watch"): void {
  const grip = $(kind + "Resize") as HTMLElement | null;
  if (!grip) return;
  const pane = grip.parentElement!;
  const isVertical = kind !== "panel";
  const property = "--" + kind + "-size";
  const size = () => isVertical ? pane.offsetWidth : pane.offsetHeight;
  const position = (e: PointerEvent) => (kind === "sidebar" ? e.clientX : kind === "watch" ? -e.clientX : -e.clientY);
  const resize = (pixels: number) => {
    document.body.style.setProperty(property, pixels + "px");
  };
  let origin = 0;
  const stopDrag = () => grip.classList.remove("dragging");
  grip.onpointerdown = (e) => {
    if (!e.isPrimary || e.button !== 0) return;
    origin = size() - position(e);
    grip.classList.add("dragging");
    grip.setPointerCapture(e.pointerId);
  };
  grip.onpointermove = (e) => {
    if (grip.hasPointerCapture(e.pointerId)) resize(origin + position(e));
  };
  grip.onpointerup = stopDrag;
  grip.onpointercancel = stopDrag;
  grip.onlostpointercapture = stopDrag;
  grip.ondblclick = () => { document.body.style.removeProperty(property); };
  grip.onkeydown = (e) => {
    const grow = kind === "sidebar" ? "ArrowRight" : kind === "watch" ? "ArrowLeft" : "ArrowUp";
    const shrink = kind === "sidebar" ? "ArrowLeft" : kind === "watch" ? "ArrowRight" : "ArrowDown";
    if (e.key !== grow && e.key !== shrink) return;
    e.preventDefault();
    resize(size() + (e.key === grow ? 24 : -24));
  };
}

export function initTabs(): void {
  initSplitter("sidebar");
  initSplitter("watch");
  initSplitter("panel");
  document.querySelectorAll(".tabs").forEach((group) => {
    const tabs = Array.from(
      group.querySelectorAll(
        ':scope > div > [role="tab"], :scope > [role="tablist"] > [role="tab"], :scope > .bottom-tab-header > [role="tablist"] > [role="tab"]',
      ),
    ) as HTMLElement[];
    const panels = Array.from(
      group.querySelectorAll(
        ':scope > [role="tabpanel"], :scope > .right-tab-content > [role="tabpanel"], :scope > .opt-panels-body > [role="tabpanel"], :scope > .find-panels-body > [role="tabpanel"]',
      ),
    ) as HTMLElement[];
    const select = (tab: HTMLElement) => {
      tabs.forEach((t) => {
        const active = t === tab;
        t.setAttribute("aria-selected", active ? "true" : "false");
        t.setAttribute("tabindex", active ? "0" : "-1");
      });
      panels.forEach((p) => {
        const match = p.getAttribute("aria-labelledby") === tab.id;
        p.hidden = !match;
        if (match) p.setAttribute("tabindex", "0");
        else p.removeAttribute("tabindex");
      });
      if (group.closest("#bottomDrawer")) {
        $("clearOutputBtn").hidden = tab.id !== "btab-output";
        $("buildOutputStatus").hidden = tab.id !== "btab-output";
      }
      if (tab.closest(".bottom-tab-header, .right-tabs")) tab.scrollIntoView({ block: "nearest", inline: "nearest" });
      if (tab.id === "btab-disasm" && state.activeSession) refreshDisassembly();
      if (tab.id === "btab-memory" && state.activeSession) refreshMemoryDump();
      if (group.classList.contains("right-tabs")) {
        const titleEl = $("debugSidebarTitle");
        titleEl.textContent = tab.id.startsWith("rtab-w") ? "Live " + tab.textContent : tab.textContent;
      }
    };
    tabs.forEach((t, idx) => {
      t.addEventListener("click", () => select(t));
      t.addEventListener("keydown", (e) => {
        if (e.key === "ArrowRight") {
          const n = tabs[(idx + 1) % tabs.length];
          select(n);
          n.focus();
        } else if (e.key === "ArrowLeft") {
          const p = tabs[(idx - 1 + tabs.length) % tabs.length];
          select(p);
          p.focus();
        }
      });
    });
  });
}

export function initDialogClosedByFallback(): void {
  if ("closedBy" in HTMLDialogElement.prototype) return;
  const outside = (e: PointerEvent, dialog: Element) => {
    const r = dialog.getBoundingClientRect();
    return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
  };
  for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
    let pressedOutside = false;
    dialog.addEventListener("pointerdown", (e) => { pressedOutside = outside(e as PointerEvent, dialog); });
    dialog.addEventListener("pointerup", (e) => {
      if (pressedOutside && outside(e as PointerEvent, dialog)) (dialog as HTMLDialogElement).close();
    });
  }
}

export function initTheme(): void {
  const saved = localStorage.getItem("mcu-ide-theme");
  if (saved === "light" || saved === "dark") document.documentElement.setAttribute("data-theme", saved);
  $("themeToggleBtn").addEventListener("click", () => {
    const cur = document.documentElement.getAttribute("data-theme") || "dark";
    const next = cur === "dark" ? "light" : "dark";
    document.documentElement.setAttribute("data-theme", next);
    localStorage.setItem("mcu-ide-theme", next);
    syncMonacoTheme();
    syncTerminalThemes();
    syncFileIconColorScheme();
    window.__mcuOnScopeThemeChange?.();
  });
  window.matchMedia?.("(prefers-color-scheme: light)").addEventListener?.("change", () => {
    syncMonacoTheme();
    syncFileIconColorScheme();
  });
}

export async function loadDoctor(): Promise<void> {
  const { json } = await api("/api/doctor");
  const probes = Array.isArray(json.probes) ? json.probes : [];
  state.availableProbes = probes.map((p: any) => ({ serial: p.serial, identifier: p.identifier }));
  const sel = $("opt_live_probe");
  if (sel) {
    sel.replaceChildren();
    probes.forEach((p: any) => {
      sel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
    });
    sel.appendChild(el("option", { value: "sim-ide", text: "Simulated STM32H723 (sim-ide)" }));
  }
  logEvent(`Doctor ready. UV4=${json.tools?.UV4 || "MISSING"}, probes=${probes.length}`);
}

export interface DiagBannerAction {
  label: string;
  onClick: () => void;
  primary?: boolean;
}

export function showDiagBanner(
  text: string,
  isWarn: boolean,
  actionLabel?: string | null,
  onAction?: (() => void) | null,
  extraActions?: DiagBannerAction[] | null,
): void {
  const banner = $("editorDiagBanner");
  delete banner.dataset.kind;
  banner.className = isWarn ? "diag-banner warn small" : "diag-banner small";
  $("editorDiagText").textContent = text;
  const extra = document.getElementById("editorDiagExtraActions");
  if (extra) {
    extra.replaceChildren();
    if (Array.isArray(extraActions)) {
      for (const item of extraActions) {
        extra.appendChild(el("button", {
          type: "button",
          class: item.primary ? "btn btn-xs btn-primary" : "btn btn-xs",
          text: item.label,
          onclick: item.onClick,
        }));
      }
    }
  }
  const act = $("editorDiagAction");
  if (actionLabel && typeof onAction === "function") {
    act.textContent = actionLabel;
    act.onclick = onAction;
    act.hidden = false;
  } else {
    act.hidden = true;
    act.onclick = null;
  }
  banner.hidden = false;
}

let mcpCopyWired = false;
let lastMcpInfo: {
  pipe_name?: string;
  agy_add_cmd?: string;
  mcp_json?: string;
  connect_prompt?: string;
} = {};

function wireMcpCopyButtons(): void {
  if (mcpCopyWired) return;
  mcpCopyWired = true;
  const bind = (btnId: string, getter: () => string, label: string) => {
    const btn = document.getElementById(btnId) as HTMLButtonElement | null;
    if (!btn) return;
    btn.addEventListener("click", async () => {
      const text = getter();
      if (!text) return;
      try {
        await navigator.clipboard.writeText(text);
        const orig = btn.textContent || label;
        btn.textContent = "已复制";
        window.setTimeout(() => {
          btn.textContent = orig;
        }, 1200);
      } catch {
        // Fallback when clipboard API is unavailable in restricted webview contexts.
        const ta = document.createElement("textarea");
        ta.value = text;
        ta.style.position = "fixed";
        ta.style.opacity = "0";
        document.body.appendChild(ta);
        ta.select();
        document.execCommand("copy");
        document.body.removeChild(ta);
      }
    });
  };
  bind("mcpCopyAgyBtn", () => lastMcpInfo.agy_add_cmd || "", "复制 agy 命令");
  bind("mcpCopyJsonBtn", () => lastMcpInfo.mcp_json || "", "复制 MCP JSON");
  bind("mcpCopyPromptBtn", () => lastMcpInfo.connect_prompt || "", "复制连接提示词");
}

export async function refreshMcpInfo(): Promise<void> {
  wireMcpCopyButtons();
  const pipeEl = document.getElementById("mcpPipeLabel");
  const prevEl = document.getElementById("mcpPromptPreview");
  if (!pipeEl && !prevEl) return;
  const { json } = await api("/api/mcp/info");
  if (!json.ok || !json.data) return;
  lastMcpInfo = json.data;
  if (pipeEl) pipeEl.textContent = json.data.pipe_name ? `(${json.data.pipe_name})` : "";
  if (prevEl) {
    prevEl.textContent = `${json.data.agy_add_cmd || ""}\n\n${json.data.connect_prompt || ""}`;
  }
}

export async function refreshGrants(): Promise<void> {
  void refreshMcpInfo();
  const { json } = await api("/api/auth/grants");
  const tbody = $("authTableBody");
  tbody.replaceChildren();
  for (const g of json.ok && Array.isArray(json.data) ? json.data : []) {
    const actions = el("td", {});
    if (g.status === "pending") {
      actions.append(
        el("button", {
          type: "button",
          class: "btn btn-xs btn-primary",
          text: "批准",
          style: "margin-right:4px",
          onclick: async () => {
            await api("/api/auth/approve", { method: "POST", body: JSON.stringify({ grant_id: g.grant_id }) });
            refreshGrants();
          },
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs btn-danger",
          text: "拒绝",
          onclick: async () => {
            await api("/api/auth/deny", { method: "POST", body: JSON.stringify({ grant_id: g.grant_id }) });
            refreshGrants();
          },
        }),
      );
    } else actions.textContent = "—";
    let detailText = JSON.stringify(g.operation);
    if (g.operation?.kind === "flash") {
      const sha = (g.operation.elf_sha256 || "").slice(0, 12);
      const ranges = (g.operation.erase_ranges || [])
        .map(([s, e]: [number, number]) => `0x${s.toString(16)}..0x${e.toString(16)}`)
        .join(",");
      detailText = `FLASH ${g.operation.chip || ""} -> ${g.probe_serial} | sha256=${sha}… | ${g.operation.erase_mode || "erase_sectors"} | verify=${g.operation.verify} | ${ranges}`;
    }
    tbody.appendChild(el("tr", {}, [
      el("td", { class: "mono", text: g.grant_id }),
      el("td", { text: g.requested_by }),
      el("td", { class: "mono small", text: detailText }),
      el("td", { text: g.status }),
      actions,
    ]));
  }
}

export function positionMenuFallback(popover: HTMLElement, trigger: HTMLElement): void {
  if (CSS.supports("position-area", "block-end")) return;
  const r = trigger.getBoundingClientRect();
  popover.style.left = `${Math.max(4, Math.min(r.left, window.innerWidth - 220))}px`;
  popover.style.top = `${Math.max(4, r.bottom + 2)}px`;
}

export function closeAllMenus(): void {
  document.querySelectorAll(".menu-popover").forEach((m: any) => {
    try { if (m.matches(":popover-open")) m.hidePopover(); } catch { /* ignore */ }
  });
}
