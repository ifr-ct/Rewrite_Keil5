import { $, api, el, logEvent, normalizePathKey, saveBreakpointConfigsToStorage, saveBreakpointsToStorage, state } from "../core/state";
import type { BoundBreakpointInfo, SavedBreakpointConfig } from "../core/types";

export interface BreakpointDialogPrefill {
  expression?: string;
  condition?: string;
  count?: number;
  command?: string;
  access?: "read" | "write" | "read_write" | null;
  size?: number;
  size_unit?: "bytes" | "objects";
  editId?: number;
  editKey?: string;
}

let selectedKey: string | null = null;
let selectedId: number | null = null;
let onSnapshotCb: ((snap: any) => void) | null = null;
let onChangedCb: (() => void) | null = null;

export function registerBreakpointsDialogCallbacks(
  onSnapshot: (snap: any) => void,
  onChanged: () => void,
): void {
  onSnapshotCb = onSnapshot;
  onChangedCb = onChanged;
}

function normalizeAccessFromChecks(): "read" | "write" | "read_write" | null {
  const rd = Boolean(($("bpDlgAccessRead") as HTMLInputElement | null)?.checked);
  const wr = Boolean(($("bpDlgAccessWrite") as HTMLInputElement | null)?.checked);
  if (rd && wr) return "read_write";
  if (rd) return "read";
  if (wr) return "write";
  return null;
}

function syncAccessControls(): void {
  const access = normalizeAccessFromChecks();
  const isWp = access !== null;
  const sizeInput = $("bpDlgSize") as HTMLInputElement | null;
  const unitBytes = $("bpDlgUnitBytes") as HTMLInputElement | null;
  const unitObjects = $("bpDlgUnitObjects") as HTMLInputElement | null;
  if (sizeInput) sizeInput.disabled = !isWp;
  if (unitBytes) unitBytes.disabled = !isWp;
  if (unitObjects) unitObjects.disabled = !isWp;
}

function setStatus(msg: string, isError = false): void {
  const node = $("bpDlgStatus");
  if (!node) return;
  node.textContent = msg;
  node.style.color = isError ? "var(--err)" : "var(--muted)";
}

function formatAccessShort(access?: "read" | "write" | "read_write" | null): string {
  if (access === "read") return "R";
  if (access === "write") return "W";
  if (access === "read_write") return "RW";
  return "";
}

function parseSourceLineExpr(raw: string): { file: string; line: number } | null {
  const m = /^(.+):(\d+)$/.exec(raw.trim());
  if (!m || raw.trim().toLowerCase().startsWith("0x")) return null;
  const ln = Number.parseInt(m[2], 10);
  if (!Number.isInteger(ln) || ln <= 0) return null;
  return { file: m[1].trim(), line: ln };
}

function fillFormFromItem(item: {
  expression?: string | null;
  file?: string | null;
  line?: number | null;
  address?: number | null;
  condition?: string | null;
  hit_count_target?: number;
  command?: string | null;
  access?: "read" | "write" | "read_write" | null;
  size?: number | null;
  size_unit?: "bytes" | "objects";
}): void {
  const expr = item.expression
    || (item.file && item.line ? `${item.file}:${item.line}` : "")
    || (item.address ? `0x${item.address.toString(16).padStart(8, "0")}` : "");
  ($("bpDlgExpr") as HTMLInputElement).value = expr;
  ($("bpDlgCond") as HTMLInputElement).value = item.condition || "";
  ($("bpDlgCount") as HTMLInputElement).value = String(Math.max(1, item.hit_count_target || 1));
  ($("bpDlgCmd") as HTMLInputElement).value = item.command || "";
  ($("bpDlgAccessRead") as HTMLInputElement).checked = item.access === "read" || item.access === "read_write";
  ($("bpDlgAccessWrite") as HTMLInputElement).checked = item.access === "write" || item.access === "read_write";
  ($("bpDlgSize") as HTMLInputElement).value = String(Math.max(1, item.size || 1));
  const unitObjects = $("bpDlgUnitObjects") as HTMLInputElement;
  const unitBytes = $("bpDlgUnitBytes") as HTMLInputElement;
  if (item.size_unit === "objects") {
    unitObjects.checked = true;
  } else {
    unitBytes.checked = true;
  }
  syncAccessControls();
}

function upsertLocalConfig(cfg: SavedBreakpointConfig): void {
  const list = state.breakpointConfigs || [];
  const idx = list.findIndex((c) => c.key === cfg.key);
  if (idx >= 0) list[idx] = cfg;
  else list.push(cfg);
  state.breakpointConfigs = list;
  saveBreakpointConfigsToStorage();

  if (cfg.kind === "execution" && cfg.file && cfg.line) {
    const key = normalizePathKey(cfg.file);
    let set = state.sourceBreakpoints.get(key);
    if (!set) {
      set = new Set();
      state.sourceBreakpoints.set(key, set);
    }
    set.add(cfg.line);
    saveBreakpointsToStorage();
  }
}

export function removeLocalConfigForSource(filePath: string, line: number): void {
  const norm = normalizePathKey(filePath);
  const base = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
  state.breakpointConfigs = (state.breakpointConfigs || []).filter((c) => {
    if (c.kind !== "execution" || !c.file || c.line !== line) return true;
    const cn = normalizePathKey(c.file);
    const cbase = (c.file.split(/[\\/]/).pop() || c.file).toLowerCase();
    return cn !== norm && cbase !== base;
  });
  saveBreakpointConfigsToStorage();
}

export function getSavedConfigForSource(filePath: string, line: number): SavedBreakpointConfig | undefined {
  const norm = normalizePathKey(filePath);
  const base = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
  return (state.breakpointConfigs || []).find((c) => {
    if (c.kind !== "execution" || !c.file || c.line !== line) return false;
    const cn = normalizePathKey(c.file);
    const cbase = (c.file.split(/[\\/]/).pop() || c.file).toLowerCase();
    return cn === norm || cbase === base;
  });
}

export function renderBreakpointsDialogList(): void {
  const listEl = $("bpDlgList");
  if (!listEl) return;
  listEl.replaceChildren();

  const bound: BoundBreakpointInfo[] = state.activeSession ? (state.boundBreakpoints || []) : [];
  const saved: SavedBreakpointConfig[] = state.breakpointConfigs || [];
  let fpbCount = 0;
  let dwtCount = 0;

  interface DisplayRow {
    rowKey: string;
    id: number | null;
    kind: "execution" | "watchpoint";
    enabled: boolean;
    label: string;
    meta: string;
    err: string | null;
    onSelect: () => void;
    onToggle: (checked: boolean) => Promise<void>;
  }

  const rows: DisplayRow[] = [];

  if (state.activeSession && bound.length > 0) {
    for (const b of bound) {
      const isWp = b.kind === "watchpoint";
      if (isWp && b.enabled !== false) dwtCount += 1;
      if (!isWp && b.enabled !== false) fpbCount += 1;
      const base = b.file ? (b.file.split(/[\\/]/).pop() || b.file) : "";
      const loc = isWp
        ? `${b.expression || `0x${b.address.toString(16).padStart(8, "0")}`} @ 0x${b.address.toString(16).padStart(8, "0")}`
        : base && b.line
          ? `${base}:${b.line} @ 0x${b.address.toString(16).padStart(8, "0")}`
          : `0x${b.address.toString(16).padStart(8, "0")}${b.symbol ? ` (${b.symbol})` : ""}`;
      const metaParts: string[] = [];
      if (b.condition) metaParts.push(`if ${b.condition}`);
      if ((b.hit_count_target || 1) > 1) metaParts.push(`cnt ${b.hit_count || 0}/${b.hit_count_target}`);
      if ((b.total_hits || 0) > 0) metaParts.push(`hits=${b.total_hits}`);
      if (b.command) metaParts.push(`log: ${b.command}`);
      const rKey = `bound:${b.id ?? b.address}`;
      rows.push({
        rowKey: rKey,
        id: b.id ?? null,
        kind: isWp ? "watchpoint" : "execution",
        enabled: b.enabled !== false,
        label: isWp
          ? `${loc} [${formatAccessShort(b.access)} ${b.size || 4}B${b.watchpoint_mode === "hw_value" || b.hw_match_value != null ? " · HW" : b.watchpoint_mode === "sw_poll" ? " · SW-Poll" : b.condition ? " · SW" : ""}]`
          : loc,
        meta: metaParts.join(" · "),
        err: b.last_error || null,
        onSelect: () => {
          selectedKey = rKey;
          selectedId = b.id ?? null;
          fillFormFromItem(b);
          renderBreakpointsDialogList();
        },
        onToggle: async (checked: boolean) => {
          if (b.id == null) return;
          const { json } = await api("/api/debug/breakpoint", {
            method: "POST",
            body: JSON.stringify({
              session_id: state.activeSession?.session_id,
              action: "toggle",
              id: b.id,
              enabled: checked,
            }),
          });
          if (json.ok) onSnapshotCb?.(json.data);
          else setStatus(json.error?.message || "Toggle failed", true);
        },
      });
    }
  } else {
    for (const c of saved) {
      const isWp = c.kind === "watchpoint";
      const metaParts: string[] = [];
      if (c.condition) metaParts.push(`if ${c.condition}`);
      if ((c.hit_count_target || 1) > 1) metaParts.push(`cnt 1/${c.hit_count_target}`);
      if (c.command) metaParts.push(`log: ${c.command}`);
      rows.push({
        rowKey: `saved:${c.key}`,
        id: null,
        kind: c.kind,
        enabled: c.enabled,
        label: isWp ? `${c.expression} [${formatAccessShort(c.access)} ${c.size || 1}${c.size_unit === "objects" ? " obj" : "B"}]` : c.expression,
        meta: metaParts.join(" · ") || "待调试会话连接后同步",
        err: null,
        onSelect: () => {
          selectedKey = `saved:${c.key}`;
          selectedId = null;
          fillFormFromItem(c);
          renderBreakpointsDialogList();
        },
        onToggle: async (checked: boolean) => {
          c.enabled = checked;
          saveBreakpointConfigsToStorage();
          onChangedCb?.();
          renderBreakpointsDialogList();
        },
      });
    }
    // Also list plain sourceBreakpoints that have no saved config record yet
    for (const [key, set] of state.sourceBreakpoints.entries()) {
      const openTab = state.openTabs.find((t) => normalizePathKey(t.path) === key);
      const fullPath = openTab?.path || key;
      const base = fullPath.split(/[\\/]/).pop() || fullPath;
      for (const ln of Array.from(set).sort((a, b) => a - b)) {
        if (getSavedConfigForSource(fullPath, ln)) continue;
        const rKey = `src:${key}:${ln}`;
        rows.push({
          rowKey: rKey,
          id: null,
          kind: "execution",
          enabled: true,
          label: `${base}:${ln}`,
          meta: "源码断点 (待同步)",
          err: null,
          onSelect: () => {
            selectedKey = rKey;
            selectedId = null;
            fillFormFromItem({ file: fullPath, line: ln, hit_count_target: 1 });
            renderBreakpointsDialogList();
          },
          onToggle: async () => {},
        });
      }
    }
  }

  if (!rows.length) {
    listEl.appendChild(el("div", {
      class: "muted small",
      style: "padding:12px;text-align:center",
      text: "暂无断点或数据观察点。在下方输入 Expression 后点击 Define 添加。",
    }));
  } else {
    for (const r of rows) {
      const badgeClass = r.kind === "watchpoint"
        ? "bp-dlg-kind is-wp"
        : r.meta.includes("if ")
          ? "bp-dlg-kind is-cond"
          : "bp-dlg-kind";
      const badgeText = r.kind === "watchpoint" ? "DWT" : r.meta.includes("if ") ? "IF" : "BP";
      const chk = el("input", {
        type: "checkbox",
        onclick: (e: MouseEvent) => e.stopPropagation(),
        onchange: (e: Event) => {
          void r.onToggle((e.target as HTMLInputElement).checked);
        },
      }) as HTMLInputElement;
      chk.checked = r.enabled;

      listEl.appendChild(el("div", {
        class: `bp-dlg-row${selectedKey === r.rowKey ? " is-selected" : ""}`,
        onclick: r.onSelect,
      }, [
        chk,
        el("span", { class: badgeClass, text: badgeText }),
        el("div", { style: "min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" }, [
          el("span", { text: r.label }),
          r.meta ? el("span", { class: "muted", text: `  —  ${r.meta}` }) : el("span"),
        ]),
        r.err ? el("span", { class: "bp-badge-failed", text: `⚠ ${r.err}` }) : el("span"),
      ]));
    }
  }

  const killSel = $("bpDlgKillSelBtn") as HTMLButtonElement | null;
  if (killSel) killSel.disabled = !selectedKey;

  if (state.activeSession) {
    setStatus(`FPB: ${fpbCount}/6 · DWT: ${dwtCount}/4`);
  } else {
    setStatus("未连接调试器：断点与观察点已保存到本地，开始调试时自动同步。");
  }
}

export function openBreakpointsDialog(prefill?: BreakpointDialogPrefill): void {
  const dlg = $("breakpointsDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  selectedId = prefill?.editId ?? null;
  selectedKey = prefill?.editKey ?? (prefill?.editId != null ? `bound:${prefill.editId}` : null);
  if (prefill) {
    fillFormFromItem({
      expression: prefill.expression,
      condition: prefill.condition,
      hit_count_target: prefill.count,
      command: prefill.command,
      access: prefill.access ?? null,
      size: prefill.size ?? 1,
      size_unit: prefill.size_unit ?? "bytes",
    });
  } else {
    syncAccessControls();
  }
  renderBreakpointsDialogList();
  if (!dlg.open) dlg.showModal();
  ($("bpDlgExpr") as HTMLInputElement | null)?.focus();
}

async function handleDefine(): Promise<void> {
  const expr = ($("bpDlgExpr") as HTMLInputElement).value.trim();
  if (!expr) {
    setStatus("请输入 Expression (如 main.c:42、0x08000208 或 huart3.RxState)。", true);
    return;
  }
  const condRaw = ($("bpDlgCond") as HTMLInputElement).value.trim();
  const countVal = Math.max(1, Number.parseInt(($("bpDlgCount") as HTMLInputElement).value || "1", 10) || 1);
  const cmdRaw = ($("bpDlgCmd") as HTMLInputElement).value.trim();
  const access = normalizeAccessFromChecks();
  const sizeVal = Math.max(1, Number.parseInt(($("bpDlgSize") as HTMLInputElement).value || "1", 10) || 1);
  const sizeUnit: "bytes" | "objects" = ($("bpDlgUnitObjects") as HTMLInputElement).checked ? "objects" : "bytes";
  const fl = access === null ? parseSourceLineExpr(expr) : null;
  const isAddr = access === null && /^0x[0-9a-f]+$/i.test(expr);

  const payload: any = {
    action: selectedId != null ? "update" : "set",
    kind: access !== null ? "watchpoint" : "execution",
    expression: expr,
    condition: condRaw || undefined,
    hit_count_target: countVal,
    command: cmdRaw || undefined,
    enabled: true,
  };
  if (selectedId != null) payload.id = selectedId;
  if (access !== null) {
    payload.access = access;
    payload.size = sizeVal;
    payload.size_unit = sizeUnit;
  } else if (fl) {
    payload.file = fl.file;
    payload.line = fl.line;
  } else if (isAddr) {
    payload.address = Number.parseInt(expr, 16);
  }

  const cfgKey = access !== null
    ? `wp:${expr}:${access}`
    : fl
      ? `src:${normalizePathKey(fl.file)}:${fl.line}`
      : `exec:${expr}`;
  const cfg: SavedBreakpointConfig = {
    key: cfgKey,
    kind: access !== null ? "watchpoint" : "execution",
    expression: expr,
    file: fl?.file ?? null,
    line: fl?.line ?? null,
    address: isAddr ? Number.parseInt(expr, 16) : null,
    condition: condRaw || null,
    hit_count_target: countVal,
    command: cmdRaw || null,
    access,
    size: access !== null ? sizeVal : null,
    size_unit: access !== null ? sizeUnit : undefined,
    enabled: true,
  };

  if (state.activeSession) {
    const { json } = await api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({ ...payload, session_id: state.activeSession.session_id }),
    });
    if (!json.ok) {
      setStatus(json.error?.message || "Define breakpoint failed", true);
      return;
    }
    upsertLocalConfig(cfg);
    onSnapshotCb?.(json.data);
    selectedId = null;
    logEvent(`Defined ${cfg.kind === "watchpoint" ? "DWT watchpoint" : "breakpoint"}: ${expr}`, "ok");
    renderBreakpointsDialogList();
  } else {
    upsertLocalConfig(cfg);
    onChangedCb?.();
    renderBreakpointsDialogList();
    setStatus("已保存配置，连接调试器后自动下发。");
  }
}

async function handleKillSelected(): Promise<void> {
  if (!selectedKey) return;
  if (state.activeSession && selectedId != null) {
    const target = (state.boundBreakpoints || []).find((b) => b.id === selectedId);
    const { json } = await api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession.session_id,
        action: "clear",
        id: selectedId,
      }),
    });
    if (!json.ok) {
      setStatus(json.error?.message || "Kill selected failed", true);
      return;
    }
    if (target?.file && target?.line) {
      const k = normalizePathKey(target.file);
      state.sourceBreakpoints.get(k)?.delete(target.line);
      if (state.sourceBreakpoints.get(k)?.size === 0) state.sourceBreakpoints.delete(k);
      saveBreakpointsToStorage();
      removeLocalConfigForSource(target.file, target.line);
    } else if (target?.kind === "watchpoint") {
      state.breakpointConfigs = (state.breakpointConfigs || []).filter(
        (c) => !(c.kind === "watchpoint" && c.expression === target.expression),
      );
      saveBreakpointConfigsToStorage();
    }
    selectedKey = null;
    selectedId = null;
    onSnapshotCb?.(json.data);
    renderBreakpointsDialogList();
  } else if (selectedKey.startsWith("saved:")) {
    const k = selectedKey.slice("saved:".length);
    const removed = (state.breakpointConfigs || []).find((c) => c.key === k);
    state.breakpointConfigs = (state.breakpointConfigs || []).filter((c) => c.key !== k);
    saveBreakpointConfigsToStorage();
    if (removed?.file && removed?.line) {
      const sk = normalizePathKey(removed.file);
      state.sourceBreakpoints.get(sk)?.delete(removed.line);
      if (state.sourceBreakpoints.get(sk)?.size === 0) state.sourceBreakpoints.delete(sk);
      saveBreakpointsToStorage();
    }
    selectedKey = null;
    onChangedCb?.();
    renderBreakpointsDialogList();
  } else if (selectedKey.startsWith("src:")) {
    const rest = selectedKey.slice("src:".length);
    const lastColon = rest.lastIndexOf(":");
    const sk = rest.slice(0, lastColon);
    const ln = Number.parseInt(rest.slice(lastColon + 1), 10);
    state.sourceBreakpoints.get(sk)?.delete(ln);
    if (state.sourceBreakpoints.get(sk)?.size === 0) state.sourceBreakpoints.delete(sk);
    saveBreakpointsToStorage();
    selectedKey = null;
    onChangedCb?.();
    renderBreakpointsDialogList();
  }
}

async function handleKillAll(): Promise<void> {
  if (state.activeSession) {
    const { json } = await api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession.session_id,
        action: "clear_all",
      }),
    });
    if (!json.ok) {
      setStatus(json.error?.message || "Kill all failed", true);
      return;
    }
    state.sourceBreakpoints.clear();
    state.breakpointConfigs = [];
    saveBreakpointsToStorage();
    saveBreakpointConfigsToStorage();
    selectedKey = null;
    selectedId = null;
    onSnapshotCb?.(json.data);
    renderBreakpointsDialogList();
  } else {
    state.sourceBreakpoints.clear();
    state.breakpointConfigs = [];
    saveBreakpointsToStorage();
    saveBreakpointConfigsToStorage();
    selectedKey = null;
    selectedId = null;
    onChangedCb?.();
    renderBreakpointsDialogList();
  }
}

export function initBreakpointsDialog(): void {
  $("bpDlgAccessRead")?.addEventListener("change", syncAccessControls);
  $("bpDlgAccessWrite")?.addEventListener("change", syncAccessControls);
  $("bpDlgDefineBtn")?.addEventListener("click", () => { void handleDefine(); });
  $("bpDlgKillSelBtn")?.addEventListener("click", () => { void handleKillSelected(); });
  $("bpDlgKillAllBtn")?.addEventListener("click", () => { void handleKillAll(); });
  $("bpDlgCloseBtn")?.addEventListener("click", () => {
    ($("breakpointsDialog") as HTMLDialogElement | null)?.close();
  });
  $("bpDlgExpr")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") { e.preventDefault(); void handleDefine(); }
  });
  $("bpDlgCond")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") { e.preventDefault(); void handleDefine(); }
  });
  $("bpManageBtn")?.addEventListener("click", () => openBreakpointsDialog());
  window.__mcuOnBreakpointsUpdated = () => {
    const dlg = $("breakpointsDialog") as HTMLDialogElement | null;
    if (dlg?.open) renderBreakpointsDialogList();
  };
}
