import { $, PALETTE, activateTab, api, appendOutputLine, el, logEvent, normalizePathKey, openOutputPanel, resolveEffectiveRunConfig, state, tsNow } from "../core/state";
import type { DebugStartMode, WatchVar } from "../core/types";
import { setDebugMode } from "../core/shell";
import { getSavedConfigForSource, openBreakpointsDialog, registerBreakpointsDialogCallbacks } from "./breakpointsDialog";
import { getMonacoEditor, getSelectedVariableExpression, renderBreakpointsList, syncEditorDecorations } from "../editor/monaco";
import { openEditorFile } from "../editor/tabs";
import { refreshMemoryUsage } from "../project/project";
import { refreshProbeDropdowns } from "../project/driverSetup";
import { openTargetOptions } from "../project/options";
import { scheduleSaveWorkspaceMemory } from "../core/workspaceMemory";
import { addWatchVarToScope } from "../scope/scope";

export async function refreshLiveStatus(): Promise<void> {
  const { json } = await api("/api/live/status");
  const active = json.data?.active || null;
  if (!active) {
    userPausedPolling = false;
    setDebugMode(false, null);
    syncFirmwareMatchUi();
    return;
  }
  setDebugMode(true, active);
  syncFirmwareMatchUi();
  if (active.elf_path && !state.elfPath) {
    state.elfPath = active.elf_path;
    await loadSymbols();
  }
  await loadWhitelist();
  if (state.elfPath) {
    await hydrateUnresolvedWatchItems();
  }
  if (!state.polling && !userPausedPolling) {
    startPolling();
  }
  // Read-only initial debug state snapshot (never halts core)
  const sidQs = active.session_id ? `?session_id=${encodeURIComponent(active.session_id)}` : "";
  const { json: dbg } = await api(`/api/debug/state${sidQs}`);
  if (dbg.ok && dbg.data) {
    renderDebugSnapshot(dbg.data);
  } else {
    updateRunControls();
    logEvent(`Debug state read failed: ${dbg.error?.message || "probe error"}`, "error");
  }
}

export async function loadWhitelist(): Promise<void> {
  const { json } = await api("/api/live/whitelist");
  state.whitelist = json.ok && json.data ? json.data : { rules: [] };
  renderTuneCards();
}

let loadSymbolsSeq = 0;

export function invalidatePendingSymbolLoads(): void {
  loadSymbolsSeq += 1;
  addrSymbolCache.clear();
  addrLookupInFlight.clear();
}

interface AddressSymbolHint {
  name: string;
  kind: string;
  offset: number;
}

const addrSymbolCache = new Map<string, AddressSymbolHint | null>();
const addrLookupInFlight = new Set<string>();
let addrLookupTimer: number | null = null;

function addrCacheKey(addr: number): string {
  return `${state.elfPath}|${addr >>> 0}`;
}

function lookupCachedAddrSymbol(addr: number | null | undefined): AddressSymbolHint | null {
  if (!state.elfPath || addr === null || addr === undefined || (addr >>> 0) === 0) return null;
  return addrSymbolCache.get(addrCacheKey(addr)) || null;
}

function formatAddrWithHint(addr: number, prefixData: boolean): string {
  const u = addr >>> 0;
  const hex = `0x${u.toString(16).toUpperCase().padStart(8, "0")}`;
  const hint = lookupCachedAddrSymbol(u);
  if (!hint) return hex;
  const off = hint.offset ? `+0x${hint.offset.toString(16)}` : "";
  if (hint.kind === "function") return `${hex} ${hint.name}${off}`;
  return `${hex} ${prefixData ? "&" : ""}${hint.name}${off}`;
}

function scheduleWatchAddressLookups(): void {
  if (!state.elfPath || addrLookupTimer !== null) return;
  addrLookupTimer = window.setTimeout(async () => {
    addrLookupTimer = null;
    if (!state.elfPath) return;
    const reqElf = state.elfPath;
    const pending: number[] = [];
    const seen = new Set<number>();
    const collect = (nodes: WatchVar[]) => {
      for (const w of nodes) {
        let candidate: number | null = null;
        if (w.is_pointer && w.rawBits !== null && w.rawBits !== undefined && (w.rawBits >>> 0) !== 0) {
          candidate = w.rawBits >>> 0;
        } else if (w.has_children && !scalarTypeForPoll(w) && w.address !== null && w.address !== undefined && (w.address >>> 0) !== 0) {
          candidate = w.address >>> 0;
        }
        if (candidate !== null && !seen.has(candidate)) {
          const key = `${reqElf}|${candidate}`;
          if (!addrSymbolCache.has(key) && !addrLookupInFlight.has(key)) {
            seen.add(candidate);
            pending.push(candidate);
            addrLookupInFlight.add(key);
          }
        }
        if (w.expanded && w.children?.length) collect(w.children);
      }
    };
    collect(state.watch1);
    collect(state.watch2);
    if (!pending.length) return;
    try {
      const { json } = await api("/api/symbols/lookup_addrs", {
        method: "POST",
        body: JSON.stringify({ elf_path: reqElf, addresses: pending }),
      });
      const map: Record<string, AddressSymbolHint> = (json.ok && json.data?.symbols) || {};
      let foundAny = false;
      for (const addr of pending) {
        const key = `${reqElf}|${addr}`;
        const hexKey = `0x${(addr >>> 0).toString(16).padStart(8, "0")}`;
        const hit = map[hexKey] || null;
        addrSymbolCache.set(key, hit);
        if (hit) foundAny = true;
      }
      if (foundAny && state.elfPath === reqElf) {
        renderWatchTables();
      }
    } catch {
      for (const addr of pending) {
        addrSymbolCache.set(`${reqElf}|${addr}`, null);
      }
    } finally {
      for (const addr of pending) {
        addrLookupInFlight.delete(`${reqElf}|${addr}`);
      }
    }
  }, 40);
}

export async function loadSymbols(): Promise<void> {
  if (!state.elfPath) return;
  const seq = ++loadSymbolsSeq;
  const reqElf = state.elfPath;
  const { json } = await api("/api/symbols", {
    method: "POST",
    body: JSON.stringify({
      elf_path: reqElf,
      filter: $("symSearch").value.trim(),
      ram_only: $("symRamOnly").checked,
      scalar32_only: $("sym32Only").checked,
      limit: 120,
    }),
  });
  if (seq !== loadSymbolsSeq || state.elfPath !== reqElf) return;
  if (!json.ok) {
    $("symCount").textContent = `解析失败: ${json.error?.message || "error"}`;
    return;
  }
  const { artifact, total, matched, variables } = json.data;
  state.symbolsCache = variables || [];
  state.compiledBuildId = artifact?.build_id || null;
  state.compiledElfPath = reqElf;
  const nextSha = String(artifact?.elf_sha256 || "");
  if (nextSha && lastWatchElfSha256 && nextSha !== lastWatchElfSha256) {
    lastWatchElfSha256 = nextSha;
    void refreshAllWatchSymbols(true);
  } else if (nextSha) {
    lastWatchElfSha256 = nextSha;
  }
  rebindWatchVarsFromSymbols();
  $("symCount").textContent = `匹配 ${matched} / ${total}`;
  const dl = $("symbolDatalist");
  dl.replaceChildren();
  state.symbolsCache.slice(0, 60).forEach((v: any) => dl.appendChild(el("option", { value: v.name })));

  const id = artifact.identity
    ? `${artifact.identity.symbol}@0x${artifact.identity.address.toString(16).padStart(8, "0")}`
    : "无";
  $("elfMeta").replaceChildren(
    el("div", { text: `Compiler: ${artifact.compiler || "unknown"}` }),
    el("div", { class: "mono", text: `Identity: ${id}` }),
    el("div", { class: "mono muted", text: `SHA-256: ${(artifact.elf_sha256 || "").slice(0, 16)}…` }),
  );
  syncFirmwareMatchUi();

  const tbody = $("symTableBody");
  tbody.replaceChildren();
  for (const v of state.symbolsCache) {
    const addrStr = v.address !== null ? `0x${v.address.toString(16).padStart(8, "0")}` : "none";
    const typeHint = v.type_name ? ` (${v.type_name})` : "";
    tbody.appendChild(el("tr", {}, [
      el("td", { class: "mono", text: v.name, title: `${v.qualified_name}${typeHint}` }),
      el("td", { class: "mono muted", text: addrStr }),
      el("td", {}, [
        el("button", { type: "button", class: "btn btn-xs", text: "W1", onclick: () => addWatch(1, v) }),
        el("button", { type: "button", class: "btn btn-xs", text: "W2", style: "margin-left:2px", onclick: () => addWatch(2, v) }),
      ]),
    ]));
  }
}

export function getWatchList(idx: number): WatchVar[] {
  return idx === 2 ? state.watch2 : state.watch1;
}

export function allWatchVars(): WatchVar[] {
  const map = new Map<string, WatchVar>();
  const walk = (nodes: WatchVar[]) => {
    for (const w of nodes) {
      const k = w.path || w.name;
      if (!map.has(k)) map.set(k, w);
      if (w.expanded && w.children?.length) walk(w.children);
    }
  };
  walk(state.watch1);
  walk(state.watch2);
  return Array.from(map.values());
}

function scalarTypeForPoll(w: WatchVar): string | null {
  if (w.is_pointer) return "u32";
  const st = (w.scalar_type || "").toLowerCase();
  if (["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st)) return st;
  return null;
}

function getPollKey(w: WatchVar): string | null {
  if (w.poll_key) return w.poll_key;
  const st = scalarTypeForPoll(w);
  if (!st || w.address === null || w.address === undefined) return null;
  // Expanded child nodes or pointers without top-level symbol entries poll via explicit addr:type.
  if (w.path && w.path !== w.name) {
    return `0x${w.address.toString(16)}:${st}`;
  }
  if (w.is_pointer) {
    return `0x${w.address.toString(16)}:u32`;
  }
  return w.name;
}

export function allPollTargets(): Array<{ key: string; node: WatchVar }> {
  const out: Array<{ key: string; node: WatchVar }> = [];
  const seen = new Set<string>();
  const walk = (nodes: WatchVar[]) => {
    for (const w of nodes) {
      const st = scalarTypeForPoll(w);
      if (st && w.address !== null && w.address !== undefined) {
        const key = getPollKey(w);
        if (key && !seen.has(key)) {
          seen.add(key);
          out.push({ key, node: w });
        }
      }
      if (w.expanded && w.children?.length) walk(w.children);
    }
  };
  walk(state.watch1);
  walk(state.watch2);
  return out;
}

function applyResolvedSymbolToWatch(w: WatchVar, sym: any): boolean {
  if (!sym) return false;
  const isPtr = Boolean(sym.is_pointer) || Boolean(sym.type_name && /\*\s*$/.test(sym.type_name));
  const nextAddr = sym.address ?? w.address ?? null;
  const nextScalar = sym.scalar_type || (isPtr ? "u32" : (w.scalar_type || "?"));
  const nextTypeName = sym.type_name || w.type_name || null;
  const nextTypeId = sym.type_id ?? w.type_id ?? null;
  const nextHasChildren = Boolean(sym.has_children) || Boolean(w.has_children);
  const nextBitfield = Boolean(sym.is_bitfield) || Boolean(w.is_bitfield);
  const nextFnPtr = Boolean(sym.is_function_pointer) || Boolean(w.is_function_pointer);
  const nextEnums: Array<[number, string]> | undefined =
    Array.isArray(sym.enum_values) && sym.enum_values.length ? sym.enum_values : w.enum_values;
  const changed = nextAddr !== w.address
    || nextScalar !== w.scalar_type
    || nextTypeName !== w.type_name
    || nextTypeId !== w.type_id
    || nextHasChildren !== Boolean(w.has_children)
    || isPtr !== Boolean(w.is_pointer)
    || nextBitfield !== Boolean(w.is_bitfield)
    || nextFnPtr !== Boolean(w.is_function_pointer)
    || nextEnums !== w.enum_values;
  w.address = nextAddr;
  w.scalar_type = nextScalar;
  w.type_name = nextTypeName;
  w.type_id = nextTypeId;
  w.has_children = nextHasChildren;
  w.is_pointer = isPtr;
  w.is_bitfield = nextBitfield;
  w.is_function_pointer = nextFnPtr;
  w.enum_values = nextEnums;
  return changed;
}

function isWatchUnresolved(w: WatchVar): boolean {
  return (w.address === null || w.address === undefined)
    || ((w.type_id === null || w.type_id === undefined) && (w.scalar_type === "?" || !w.scalar_type));
}

let lastWatchElfSha256 = "";
const writingWatchKeys = new Set<string>();

async function resolveSymbolFromElf(name: string, force = false): Promise<any | null> {
  const trimmed = name.trim();
  if (!trimmed) return null;
  if (!force) {
    const cached = state.symbolsCache.find(
      (s: any) => (s.qualified_name === trimmed || s.name === trimmed) && (s.address != null || s.type_id != null),
    );
    if (cached) return cached;
  }
  if (!state.elfPath) return null;
  const { json } = await api("/api/symbols", {
    method: "POST",
    body: JSON.stringify({
      elf_path: state.elfPath,
      filter: trimmed,
      ram_only: false,
      scalar32_only: false,
      limit: 100,
    }),
  });
  if (!json.ok || !Array.isArray(json.data?.variables)) return null;
  const exacts = json.data.variables.filter((s: any) => s.qualified_name === trimmed || s.name === trimmed);
  if (!exacts.length) return null;
  return exacts.find((s: any) => s.address != null && (s.has_children || s.type_id != null))
    || exacts.find((s: any) => s.address != null)
    || exacts[0];
}

async function refreshExpandedChildren(node: WatchVar): Promise<void> {
  if (!state.elfPath || !node.expanded || node.type_id === null || node.type_id === undefined) return;
  let baseAddr = node.address;
  let deref = false;
  if (node.is_pointer) {
    deref = true;
    if (node.rawBits === null || node.rawBits === undefined || node.rawBits === 0) return;
    baseAddr = node.rawBits >>> 0;
  }
  if (baseAddr === null || baseAddr === undefined) return;

  const prevByName = new Map<string, WatchVar>();
  for (const ch of node.children || []) {
    prevByName.set(ch.name, ch);
  }
  const { json } = await api("/api/symbols/members", {
    method: "POST",
    body: JSON.stringify({
      elf_path: state.elfPath,
      type_id: node.type_id,
      base_address: baseAddr,
      prefix: node.path || node.name,
      deref,
    }),
  });
  if (!json.ok) return;
  const members: any[] = json.data?.members || [];
  node.children = members.map((m, mi) => {
    const prev = prevByName.get(m.name);
    const st = m.scalar_type || (m.is_pointer ? "u32" : "?");
    const pollKey = (m.address !== null && m.address !== undefined && ["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st))
      ? `0x${m.address.toString(16)}:${st}`
      : null;
    const child: WatchVar = {
      name: m.name,
      path: m.path,
      address: m.address ?? null,
      scalar_type: st,
      type_name: m.type_name || null,
      type_id: m.type_id ?? null,
      has_children: Boolean(m.has_children),
      is_pointer: Boolean(m.is_pointer),
      is_bitfield: Boolean(m.is_bitfield),
      is_function_pointer: Boolean(m.is_function_pointer),
      enum_values: Array.isArray(m.enum_values) && m.enum_values.length ? m.enum_values : undefined,
      expanded: Boolean(prev?.expanded),
      loading: false,
      children: prev?.children,
      error_text: null,
      poll_key: pollKey,
      color: prev?.color || PALETTE[(mi + 1) % PALETTE.length],
      latestVal: null,
      rawBits: null,
      rawHex: "—",
      quality: "—",
    };
    return child;
  });
  for (const ch of node.children) {
    if (ch.expanded && ch.has_children) {
      await refreshExpandedChildren(ch);
    }
  }
}

export async function refreshAllWatchSymbols(force = false): Promise<void> {
  if (!state.elfPath) return;
  const allRoots = [...state.watch1, ...state.watch2];
  if (!allRoots.length) return;
  const uniqueNames = Array.from(new Set(allRoots.map((w) => w.path || w.name)));
  let updated = false;
  for (const nm of uniqueNames) {
    const sym = await resolveSymbolFromElf(nm, force);
    if (!sym) continue;
    for (const w of allRoots) {
      if ((w.path || w.name) !== nm) continue;
      const oldAddr = w.address;
      const oldTypeId = w.type_id;
      if (applyResolvedSymbolToWatch(w, sym)) {
        updated = true;
      }
      if (w.expanded && w.has_children && (force || oldAddr !== w.address || oldTypeId !== w.type_id)) {
        await refreshExpandedChildren(w);
        updated = true;
      } else if (!w.expanded && (oldAddr !== w.address || oldTypeId !== w.type_id)) {
        w.children = undefined;
      }
    }
  }
  if (updated) {
    renderWatchTables();
    pollOnce();
  }
}

export async function hydrateUnresolvedWatchItems(): Promise<void> {
  if (!state.elfPath) return;
  const allRoots = [...state.watch1, ...state.watch2].filter(isWatchUnresolved);
  if (!allRoots.length) return;
  const uniqueNames = Array.from(new Set(allRoots.map((w) => w.path || w.name)));
  let updated = false;
  for (const nm of uniqueNames) {
    const sym = await resolveSymbolFromElf(nm);
    if (!sym) continue;
    for (const w of allRoots) {
      if ((w.path || w.name) === nm && applyResolvedSymbolToWatch(w, sym)) {
        updated = true;
      }
    }
  }
  if (updated) {
    renderWatchTables();
    pollOnce();
  }
}

export function addWatch(idx: number, symObj: any): void {
  const list = getWatchList(idx);
  const key = symObj.path || symObj.name;
  const existing = list.find((w) => (w.path || w.name) === key);
  if (existing) {
    if (applyResolvedSymbolToWatch(existing, symObj)) {
      renderWatchTables();
    }
    if (state.activeSession) activateTab(idx === 2 ? "rtab-w2" : "rtab-w1");
    return;
  }
  const isPtr = Boolean(symObj.is_pointer) || Boolean(symObj.type_name && /\*\s*$/.test(symObj.type_name));
  const node: WatchVar = {
    name: symObj.name,
    path: symObj.name,
    address: symObj.address ?? null,
    scalar_type: symObj.scalar_type || (isPtr ? "u32" : "?"),
    type_name: symObj.type_name || null,
    type_id: symObj.type_id ?? null,
    has_children: Boolean(symObj.has_children),
    is_pointer: isPtr,
    is_bitfield: Boolean(symObj.is_bitfield),
    is_function_pointer: Boolean(symObj.is_function_pointer),
    enum_values: Array.isArray(symObj.enum_values) && symObj.enum_values.length ? symObj.enum_values : undefined,
    expanded: false,
    loading: false,
    children: undefined,
    error_text: null,
    poll_key: null,
    color: PALETTE[(state.watch1.length + state.watch2.length) % PALETTE.length],
    latestVal: null,
    rawBits: null,
    rawHex: "—",
    quality: "—",
  };
  list.push(node);
  renderWatchTables();
  scheduleSaveWorkspaceMemory();
  if (state.activeSession) activateTab(idx === 2 ? "rtab-w2" : "rtab-w1");
  if (isWatchUnresolved(node) && state.elfPath) {
    resolveSymbolFromElf(node.name).then((sym) => {
      if (sym && applyResolvedSymbolToWatch(node, sym)) {
        renderWatchTables();
        pollOnce();
      }
    });
  }
}

function makeWatchTypeIcon(w: WatchVar): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 14 14");
  svg.setAttribute("width", "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("keil-ico");

  const cube = (cx: number, cy: number, s: number, top: string, left: string, right: string) => {
    const p1 = document.createElementNS(ns, "polygon");
    p1.setAttribute("points", `${cx},${cy - s} ${cx + s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx - s},${cy - s * 0.35}`);
    p1.setAttribute("fill", top);
    const p2 = document.createElementNS(ns, "polygon");
    p2.setAttribute("points", `${cx - s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx},${cy + s} ${cx - s},${cy + s * 0.4}`);
    p2.setAttribute("fill", left);
    const p3 = document.createElementNS(ns, "polygon");
    p3.setAttribute("points", `${cx + s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx},${cy + s} ${cx + s},${cy + s * 0.4}`);
    p3.setAttribute("fill", right);
    svg.append(p1, p2, p3);
  };

  if (w.has_children || w.is_pointer) {
    // Stacked struct/class cubes (Keil Watch 1 style)
    cube(5, 5, 3.2, "#fde68a", "#eab308", "#ca8a04");
    cube(9, 8.5, 3.4, "#c4b5fd", "#7c6fa0", "#5b507a");
  } else {
    // Scalar member diamond cube
    cube(7, 7, 4.0, "#93c5fd", "#3b82f6", "#1d4ed8");
  }
  return svg;
}

export async function toggleWatchExpand(idx: number, w: WatchVar): Promise<void> {
  if (!w.has_children) return;
  if (w.expanded) {
    w.expanded = false;
    renderWatchTables();
    return;
  }
  w.expanded = true;
  if (w.children && !w.is_pointer) {
    renderWatchTables();
    pollOnce();
    return;
  }
  if (!state.elfPath || w.type_id === null || w.type_id === undefined) {
    w.error_text = "<no type info>";
    w.children = [];
    renderWatchTables();
    return;
  }
  let baseAddr = w.address;
  let deref = false;
  if (w.is_pointer) {
    deref = true;
    const ptrVal = w.rawBits;
    if (ptrVal === null || ptrVal === undefined) {
      w.error_text = "<awaiting sample>";
      w.children = [];
      renderWatchTables();
      return;
    }
    if (ptrVal === 0) {
      w.error_text = "<NULL>";
      w.children = [];
      renderWatchTables();
      return;
    }
    baseAddr = ptrVal >>> 0;
  }
  if (baseAddr === null || baseAddr === undefined) {
    w.error_text = "<no address>";
    w.children = [];
    renderWatchTables();
    return;
  }

  w.loading = true;
  w.error_text = null;
  renderWatchTables();
  const { json } = await api("/api/symbols/members", {
    method: "POST",
    body: JSON.stringify({
      elf_path: state.elfPath,
      type_id: w.type_id,
      base_address: baseAddr,
      prefix: w.path || w.name,
      deref,
    }),
  });
  w.loading = false;
  if (!json.ok) {
    w.error_text = json.error?.message || "<expand failed>";
    w.children = [];
    renderWatchTables();
    return;
  }
  const members: any[] = json.data?.members || [];
  w.children = members.map((m, mi) => {
    const st = m.scalar_type || (m.is_pointer ? "u32" : "?");
    const pollKey = (m.address !== null && m.address !== undefined && ["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st))
      ? `0x${m.address.toString(16)}:${st}`
      : null;
    return {
      name: m.name,
      path: m.path,
      address: m.address ?? null,
      scalar_type: st,
      type_name: m.type_name || null,
      type_id: m.type_id ?? null,
      has_children: Boolean(m.has_children),
      is_pointer: Boolean(m.is_pointer),
      is_bitfield: Boolean(m.is_bitfield),
      is_function_pointer: Boolean(m.is_function_pointer),
      enum_values: Array.isArray(m.enum_values) && m.enum_values.length ? m.enum_values : undefined,
      expanded: false,
      loading: false,
      children: undefined,
      error_text: null,
      poll_key: pollKey,
      color: PALETTE[(mi + 1) % PALETTE.length],
      latestVal: null,
      rawBits: null,
      rawHex: "—",
      quality: "—",
    };
  });
  renderWatchTables();
  scheduleWatchAddressLookups();
  pollOnce();
}

function findEnumLabel(w: WatchVar): string | null {
  const enums = w.enum_values;
  if (!enums || !enums.length) return null;
  let numVal: number | null = typeof w.latestVal === "number" ? w.latestVal : null;
  if (numVal === null && w.rawBits !== null && w.rawBits !== undefined) {
    numVal = w.rawBits;
  }
  if (numVal === null) return null;
  const target = Math.trunc(numVal);
  const hit = enums.find(([v]) => v === target);
  return hit ? hit[1] : null;
}

function formatHexByScalar(rawBits: number | null | undefined, scalarType: string): string {
  if (rawBits === null || rawBits === undefined) return "—";
  const st = (scalarType || "").toLowerCase();
  const width = st === "u8" || st === "i8" ? 2 : st === "u16" || st === "i16" ? 4 : 8;
  return `0x${(rawBits >>> 0).toString(16).toUpperCase().padStart(width, "0")}`;
}

export function formatEditableVal(w: WatchVar): string {
  if (w.is_pointer) {
    if (w.rawBits !== null && w.rawBits !== undefined) {
      return `0x${(w.rawBits >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
    }
    return "—";
  }
  if (w.has_children && !scalarTypeForPoll(w)) {
    return w.address !== null && w.address !== undefined
      ? `0x${(w.address >>> 0).toString(16).toUpperCase().padStart(8, "0")}`
      : "—";
  }
  if (state.hexDisplay && w.rawBits !== null && w.rawBits !== undefined) {
    return formatHexByScalar(w.rawBits, w.scalar_type);
  }
  if (typeof w.latestVal === "number") return Number(w.latestVal.toPrecision(6)).toString();
  return "—";
}

export function formatVal(w: WatchVar): string {
  if (w.is_pointer) {
    if (w.rawBits !== null && w.rawBits !== undefined) {
      return formatAddrWithHint(w.rawBits, true);
    }
    return "—";
  }
  if (w.has_children && !scalarTypeForPoll(w)) {
    return w.address !== null && w.address !== undefined
      ? formatAddrWithHint(w.address, true)
      : "—";
  }
  const enumLabel = findEnumLabel(w);
  if (state.hexDisplay && w.rawBits !== null && w.rawBits !== undefined) {
    const hex = formatHexByScalar(w.rawBits, w.scalar_type);
    return enumLabel ? `${hex} ${enumLabel}` : hex;
  }
  if (typeof w.latestVal === "number") {
    const num = Number(w.latestVal.toPrecision(6)).toString();
    return enumLabel ? `${num} (${enumLabel})` : num;
  }
  return "—";
}

function parseWatchInputValue(raw: string, scalarType: string, enumValues?: Array<[number, string]>): number | null {
  const s = raw.trim();
  if (!s) return null;
  if (enumValues?.length) {
    const exact = enumValues.find(([, name]) => name.toLowerCase() === s.toLowerCase());
    if (exact) return exact[0];
  }
  if (/^0x[0-9a-f]+$/i.test(s)) {
    const bits = Number.parseInt(s, 16);
    if (!Number.isFinite(bits)) return null;
    if (scalarType === "f32" && (state.hexDisplay || s.length === 10)) {
      const buf = new ArrayBuffer(4);
      const dv = new DataView(buf);
      dv.setUint32(0, bits >>> 0, true);
      const f = dv.getFloat32(0, true);
      return Number.isFinite(f) ? f : null;
    }
    if (scalarType === "i32") return bits | 0;
    if (scalarType === "i16") return (bits << 16) >> 16;
    if (scalarType === "i8") return (bits << 24) >> 24;
    return bits >>> 0;
  }
  const n = Number(s);
  return Number.isFinite(n) ? n : null;
}

async function commitWatchInlineWrite(w: WatchVar, newValue: number, rule: any | undefined): Promise<void> {
  if (!isDebugStateKnown()) {
    logEvent("当前目标状态未知，已中止写入 Watch 变量。", "error");
    renderWatchTables();
    return;
  }
  const key = w.path || w.name;
  const session_id = state.activeSession?.session_id;
  writingWatchKeys.add(key);
  try {
    if (rule && state.activeSession?.state === "live_tune_authorized") {
      const opMode = $("tuneOpModeInput")?.value.trim() || undefined;
      const { json } = await api("/api/live/tune", {
        method: "POST",
        body: JSON.stringify({
          session_id,
          variable: w.name,
          expect_raw_bits: w.rawBits ?? undefined,
          expect_value: typeof w.latestVal === "number" ? w.latestVal : undefined,
          new_value: newValue,
          mode: rule.require_coop ? "firmware_cooperative" : "direct_ram",
          operating_mode: opMode,
        }),
      });
      if (!json.ok) {
        const msg = `Tune rejected (${w.name}): ${json.error?.code || ""} ${json.error?.message || ""}`;
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
        renderWatchTables();
        return;
      }
      addReceipt(json.data);
      w.latestVal = json.data.readback_value ?? w.latestVal;
      logEvent(`Tune ${json.data.status}: ${json.data.variable} → ${json.data.readback_value}`, "ok");
      renderWatchTables();
      return;
    }

    const { json } = await api("/api/debug/write_var", {
      method: "POST",
      body: JSON.stringify({
        session_id,
        variable: w.poll_key || w.path || w.name,
        new_value: newValue,
      }),
    });
    if (!json.ok) {
      const msg = `Write rejected (${w.name}): ${json.error?.code || ""} ${json.error?.message || ""}`;
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
      renderWatchTables();
      return;
    }
    const d = json.data;
    if (typeof d.readback_value === "number") w.latestVal = d.readback_value;
    if (Array.isArray(d.raw_bytes) && d.raw_bytes.length === 4) {
      w.rawBits = new DataView(new Uint8Array(d.raw_bytes).buffer).getUint32(0, true);
    }
    if (typeof d.raw_hex === "string") w.rawHex = d.raw_hex;
    logEvent(`Write ${w.name} = ${d.readback_value ?? newValue}`, "ok");
    renderWatchTables();
  } finally {
    writingWatchKeys.delete(key);
  }
  pollOnce();
}

function makeWatchValButton(idx: number, w: WatchVar, valCell: HTMLElement, rule: any | undefined): HTMLButtonElement {
  const formattedVal = formatVal(w);
  const writeBlocked = Boolean(state.activeSession) && !isDebugStateKnown();
  const cls = rule ? "watch-val-btn tunable" : "watch-val-btn";
  const btn = el("button", {
    type: "button",
    class: cls,
    title: writeBlocked
      ? "当前目标状态未知，暂不可写入"
      : `${formattedVal}（点击直接编辑，回车或失焦写入，Esc 取消）`,
    text: formattedVal,
    onclick: () => beginWatchInlineEdit(idx, w, valCell, rule),
  }) as HTMLButtonElement;
  btn.disabled = writeBlocked;
  return btn;
}

export function beginWatchInlineEdit(idx: number, w: WatchVar, valCell: HTMLElement, rule: any | undefined): void {
  if (!state.activeSession) return;
  if (!isDebugStateKnown()) {
    logEvent("当前目标状态未知，已禁止编辑或写入 Watch 变量。", "error");
    return;
  }
  if (state.editingWatch && state.editingWatch.idx === idx && state.editingWatch.name === (w.path || w.name)) return;
  const formatted = formatEditableVal(w);
  const initialText = formatted === "—" ? "" : formatted;
  state.editingWatch = { idx, name: w.path || w.name, initialText };

  const input = el("input", {
    type: "text",
    class: "watch-inline-input mono",
    value: initialText,
    "aria-label": `编辑 ${w.name} 值`,
  }) as HTMLInputElement;
  valCell.replaceChildren(input);
  input.focus();
  input.select();

  let done = false;
  const finish = (shouldCommit: boolean) => {
    if (done) return;
    done = true;
    const text = input.value.trim();
    state.editingWatch = null;
    valCell.replaceChildren(makeWatchValButton(idx, w, valCell, rule));
    if (!shouldCommit || text === "" || text === initialText) {
      return;
    }
    const parsed = parseWatchInputValue(text, w.scalar_type, w.enum_values);
    if (parsed === null) {
      logEvent(`无效数值: '${text}' (${w.name})`, "error");
      return;
    }
    commitWatchInlineWrite(w, parsed, rule);
  };

  input.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  });
  input.addEventListener("blur", () => finish(true));
}

function formatWatchTypeLabel(w: WatchVar): string {
  if (w.type_name) return w.type_name;
  return w.scalar_type || "?";
}

interface FlatWatchRow {
  kind: "var" | "info";
  key: string;
  node?: WatchVar;
  text?: string;
  depth: number;
  isLast: boolean;
}

function flattenWatchRows(list: WatchVar[], depth = 0, out: FlatWatchRow[] = []): FlatWatchRow[] {
  list.forEach((w, i) => {
    const key = w.path || w.name;
    out.push({ kind: "var", key, node: w, depth, isLast: i === list.length - 1 });
    if (w.expanded) {
      if (w.loading) {
        out.push({ kind: "info", key: `${key}::__loading`, text: "<loading…>", depth: depth + 1, isLast: true });
      } else if (w.error_text) {
        out.push({ kind: "info", key: `${key}::__err`, text: w.error_text, depth: depth + 1, isLast: true });
      } else if (w.children && w.children.length > 0) {
        flattenWatchRows(w.children, depth + 1, out);
      } else if (w.children && w.children.length === 0) {
        out.push({ kind: "info", key: `${key}::__empty`, text: "<no members>", depth: depth + 1, isLast: true });
      }
    }
  });
  return out;
}

function watchRowShape(row: FlatWatchRow): string {
  if (row.kind !== "var" || !row.node) return row.kind;
  const w = row.node;
  return `${w.has_children ? 1 : 0}:${w.is_pointer ? 1 : 0}:${w.expanded ? 1 : 0}:${scalarTypeForPoll(w) ? 1 : 0}`;
}

export function renderWatchTable(idx: number, tbodyId: string): void {
  const tbody = $(tbodyId);
  if (!tbody) return;
  const list = getWatchList(idx);
  const flat = flattenWatchRows(list);
  const existingRows = Array.from(tbody.querySelectorAll("tr")) as HTMLTableRowElement[];
  const sameShape = existingRows.length === flat.length
    && existingRows.every((r, i) => r.dataset.watchKey === flat[i].key && r.dataset.watchShape === watchRowShape(flat[i]));

  if (sameShape) {
    // Reconcile in-place so the actively edited variable cell keeps focus & is never refreshed.
    flat.forEach((row, i) => {
      if (row.kind !== "var" || !row.node) return;
      const w = row.node;
      const tr = existingRows[i];
      const valCell = tr.children[1] as HTMLElement | undefined;
      const typeCell = tr.children[2] as HTMLElement | undefined;
      const tLabel = formatWatchTypeLabel(w);
      if (typeCell) {
        typeCell.textContent = tLabel;
        typeCell.title = tLabel;
      }
      if (!valCell) return;
      const isEditingThis = state.editingWatch?.idx === idx && state.editingWatch?.name === (w.path || w.name);
      if (isEditingThis) return;
      const rule = (state.whitelist.rules || []).find((r: any) => r.symbol === (w.path || w.name));
      const formattedVal = formatVal(w);
      valCell.title = formattedVal;
      const isCompositeAddr = Boolean(w.has_children && !scalarTypeForPoll(w));
      if (isCompositeAddr) {
        valCell.textContent = formattedVal;
        return;
      }
      const btn = valCell.querySelector("button.watch-val-btn") as HTMLButtonElement | null;
      const writeBlocked = Boolean(state.activeSession) && !isDebugStateKnown();
      if (btn) {
        btn.className = rule ? "watch-val-btn tunable" : "watch-val-btn";
        btn.textContent = formattedVal;
        btn.disabled = writeBlocked;
        btn.title = writeBlocked
          ? "当前目标状态未知，暂不可写入"
          : `${formattedVal}（点击直接编辑，回车或失焦写入，Esc 取消）`;
      } else {
        valCell.replaceChildren(makeWatchValButton(idx, w, valCell, rule));
      }
    });
    return;
  }

  if (state.editingWatch?.idx === idx && !flat.some((f) => f.kind === "var" && f.key === state.editingWatch?.name)) {
    state.editingWatch = null;
  }
  tbody.replaceChildren();
  for (const row of flat) {
    if (row.kind === "info") {
      const indentPx = Math.max(0, (row.depth - 1) * 14);
      tbody.appendChild(el("tr", { "data-watch-key": row.key, class: "keil-csl-local" }, [
        el("td", { colspan: "4" }, [
          el("div", { class: "keil-tree-cell", style: `padding-inline-start:${indentPx}px` }, [
            el("span", { class: "keil-tree-branch", text: "└", "aria-hidden": "true" }),
            el("span", { class: "muted small mono keil-opt-out", text: row.text || "" }),
          ]),
        ]),
      ]));
      continue;
    }

    const w = row.node!;
    const rule = (state.whitelist.rules || []).find((r: any) => r.symbol === (w.path || w.name));
    const formattedVal = formatVal(w);
    const isCompositeAddr = Boolean(w.has_children && !scalarTypeForPoll(w));
    const valCell = isCompositeAddr
      ? el("td", { class: "mono watch-struct-addr", text: formattedVal, title: formattedVal })
      : el("td", { class: "mono", title: formattedVal });
    if (!isCompositeAddr) valCell.appendChild(makeWatchValButton(idx, w, valCell, rule));

    const indentPx = row.depth * 14;
    const toggleEl = w.has_children
      ? el("button", {
          type: "button",
          class: "keil-tree-toggle",
          text: w.expanded ? "−" : "+",
          "aria-expanded": w.expanded ? "true" : "false",
          "aria-label": `${w.expanded ? "折叠" : "展开"} ${w.name}`,
          onclick: (e: Event) => {
            e.stopPropagation();
            toggleWatchExpand(idx, w);
          },
        })
      : el("span", { class: "keil-tree-spacer", "aria-hidden": "true" });

    const nameChildren: Node[] = [];
    if (row.depth > 0) {
      nameChildren.push(el("span", { class: "keil-tree-branch", text: row.isLast ? "└" : "├", "aria-hidden": "true" }));
    }
    nameChildren.push(toggleEl);
    nameChildren.push(makeWatchTypeIcon(w));
    nameChildren.push(el("span", { class: "keil-tree-label mono", text: w.name }));

    const tLabel = formatWatchTypeLabel(w);
    const watchExpr = w.path || w.name;
    const actionCell = row.depth === 0
      ? el("td", { style: "white-space:nowrap" }, [
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "📈",
            title: "添加到示波器",
            onclick: () => addWatchVarToScope(w),
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "◆",
            title: "设为数据断点 (Watchpoint)…",
            onclick: () => openBreakpointsDialog({
              expression: watchExpr,
              access: "write",
              size: 1,
              size_unit: "objects",
            }),
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "×",
            onclick: () => {
              if (idx === 2) state.watch2 = state.watch2.filter((x) => (x.path || x.name) !== row.key);
              else state.watch1 = state.watch1.filter((x) => (x.path || x.name) !== row.key);
              renderWatchTables();
              scheduleSaveWorkspaceMemory();
            },
          }),
        ])
      : el("td", { style: "white-space:nowrap" }, [
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "◆",
            title: "设为数据断点 (Watchpoint)…",
            onclick: () => openBreakpointsDialog({
              expression: watchExpr,
              access: "write",
              size: 1,
              size_unit: "objects",
            }),
          }),
        ]);

    tbody.appendChild(el("tr", {
      "data-watch-key": row.key,
      "data-watch-shape": watchRowShape(row),
      class: row.depth > 0 ? "keil-csl-local" : "",
      oncontextmenu: (e: MouseEvent) => {
        e.preventDefault();
        openBreakpointsDialog({
          expression: watchExpr,
          access: "write",
          size: 1,
          size_unit: "objects",
        });
      },
    }, [
      el("td", {
        title: w.address != null ? `${w.path || w.name} @ 0x${w.address.toString(16).padStart(8, "0")}` : (w.path || w.name),
        ondblclick: () => { if (w.has_children) toggleWatchExpand(idx, w); },
      }, [
        el("div", { class: "keil-tree-cell", style: `padding-inline-start:${indentPx}px` }, nameChildren),
      ]),
      valCell,
      el("td", { class: "muted", text: tLabel, title: tLabel }),
      actionCell,
    ]));
  }
}

export function renderWatchTables(): void {
  renderWatchTable(1, "watch1Body");
  renderWatchTable(2, "watch2Body");
}

let pollInFlight = false;
let userPausedPolling = false;
let lastPollQuality = "valid";
let memAddrUserEdited = false;

export type FirmwareMatchState = "idle" | "matched" | "mismatch" | "unverified";

export function getFirmwareMatchState(): FirmwareMatchState {
  if (!state.activeSession) return "idle";
  const compiled = state.compiledBuildId || "";
  const running = state.activeSession.artifact_build_id || "";
  if (compiled && running && compiled !== running) return "mismatch";
  if (!state.activeSession.identity_source) return "unverified";
  return "matched";
}

export function syncFirmwareMatchUi(): void {
  const fwState = getFirmwareMatchState();
  const compiledShort = state.compiledBuildId ? state.compiledBuildId.slice(0, 12) : "未知";
  const runningShort = state.activeSession?.artifact_build_id
    ? String(state.activeSession.artifact_build_id).slice(0, 12)
    : "未知";
  const meta = document.getElementById("elfMeta");
  if (meta) {
    let badge = document.getElementById("firmwareMatchBadge");
    if (!badge) {
      badge = el("div", { id: "firmwareMatchBadge", class: "small" });
      meta.appendChild(badge);
    }
    if (fwState === "mismatch") {
      badge.textContent = `⚠ 固件尚未匹配：已编译候选 (${compiledShort}) ≠ 设备运行 (${runningShort})，请先烧录后再调参`;
      badge.style.color = "var(--warn)";
    } else if (fwState === "unverified") {
      badge.textContent = "ℹ 未读取到设备固件标识：仅允许被动观测，禁止基于地址主动写入";
      badge.style.color = "var(--warn)";
    } else if (fwState === "matched") {
      badge.textContent = `✓ 固件已匹配 (${runningShort})`;
      badge.style.color = "var(--ok)";
    } else if (state.compiledBuildId) {
      badge.textContent = `候选固件: ${compiledShort}（未连接设备）`;
      badge.style.color = "var(--muted)";
    } else {
      badge.textContent = "";
    }
  }
  const dbgBadge = document.getElementById("dbgModeBadge");
  if (dbgBadge && state.activeSession) {
    dbgBadge.title = fwState === "mismatch"
      ? "固件尚未匹配，已禁用主动调参"
      : fwState === "unverified"
        ? "未读取到设备固件标识，仅允许被动观测"
        : `固件已匹配 (${runningShort})`;
  }
}

export function unbindWatchChannels(preserveSelection = true): void {
  stopPolling(false);
  state.samples = [];
  lastPollQuality = "valid";
  if (!preserveSelection) {
    state.watch1 = [];
    state.watch2 = [];
    renderWatchTables();
    return;
  }
  const clearNode = (nodes: WatchVar[]) => {
    for (const w of nodes) {
      w.address = null;
      w.type_id = null;
      w.type_name = null;
      w.has_children = false;
      w.is_function_pointer = false;
      w.enum_values = undefined;
      w.expanded = false;
      w.loading = false;
      w.children = [];
      w.latestVal = null;
      w.rawBits = null;
      w.rawHex = null;
      w.quality = null;
      w.error_text = null;
    }
  };
  clearNode(state.watch1);
  clearNode(state.watch2);
  renderWatchTables();
}

function rebindWatchVarsFromSymbols(): void {
  let changed = false;
  const matchList = (nodes: WatchVar[]) => {
    for (const w of nodes) {
      if (w.address !== null && w.address !== undefined) continue;
      const targetName = (w.path || w.name || "").trim();
      const sym = state.symbolsCache.find(
        (s: any) => s.qualified_name === targetName || s.name === w.name || s.name === targetName,
      );
      if (sym) {
        if (applyResolvedSymbolToWatch(w, sym)) changed = true;
        if (w.error_text) {
          w.error_text = null;
          changed = true;
        }
      } else if (w.error_text !== "未在当前固件符号中匹配") {
        w.error_text = "未在当前固件符号中匹配";
        changed = true;
      }
    }
  };
  matchList(state.watch1);
  matchList(state.watch2);
  if (changed) renderWatchTables();
}

export async function pollOnce(): Promise<void> {
  if (pollInFlight) return;
  const targets = allPollTargets().filter(
    (t) => t.node.address !== null && t.node.address !== undefined,
  );
  const reqSessionId = state.activeSession?.session_id;
  if (!reqSessionId || !targets.length) return;
  const vars = targets.map((t) => t.key);
  const byAddr = new Map<number, WatchVar[]>();
  const byName = new Map<string, WatchVar[]>();
  for (const t of targets) {
    if (t.node.address !== null && t.node.address !== undefined) {
      const arr = byAddr.get(t.node.address) || [];
      arr.push(t.node);
      byAddr.set(t.node.address, arr);
    }
    const nm = byName.get(t.node.name) || [];
    nm.push(t.node);
    byName.set(t.node.name, nm);
  }
  pollInFlight = true;
  try {
    const { json } = await api("/api/live/poll", {
      method: "POST",
      body: JSON.stringify({ session_id: reqSessionId, vars }),
    });
    if (!state.activeSession || state.activeSession.session_id !== reqSessionId) return;
    if (!json.ok) {
      logEvent(`Poll error: ${json.error?.message || "unknown"}`, "error");
      stopPolling();
      return;
    }
    const { batch, bus_reads } = json.data;
    const q = String(batch?.quality || "valid");
    if (q !== "valid" && lastPollQuality === "valid") {
      logEvent(`Live Watch 采样异常 (${q})，等待探针恢复…`, "error");
    } else if (q === "valid" && lastPollQuality !== "valid") {
      logEvent("Live Watch 采样已恢复。", "ok");
    }
    lastPollQuality = q;
    state.batches += 1;
    state.busReads += bus_reads || 0;
    const point: { t: number; values: Record<string, number> } = { t: Date.now(), values: {} };
    for (const entry of batch.entries || []) {
      let rawBits: number | null = null;
      let rawHex = "—";
      if (entry.raw_bytes?.length === 4) {
        rawBits = new DataView(new Uint8Array(entry.raw_bytes).buffer).getUint32(0, true);
        rawHex = `0x${rawBits.toString(16).padStart(8, "0")}`;
      } else if (entry.raw_bytes?.length === 2) {
        rawBits = new DataView(new Uint8Array(entry.raw_bytes).buffer).getUint16(0, true);
        rawHex = `0x${rawBits.toString(16).padStart(4, "0")}`;
      } else if (entry.raw_bytes?.length === 1) {
        rawBits = entry.raw_bytes[0];
        rawHex = `0x${rawBits.toString(16).padStart(2, "0")}`;
      }
      const val = entry.value && typeof entry.value.value === "number" ? entry.value.value : null;
      const matchedNodes = (typeof entry.address === "number" ? byAddr.get(entry.address) : undefined)
        || byName.get(entry.variable)
        || [];
      for (const w of matchedNodes) {
        const displayKey = w.path || w.name;
        if (val !== null) point.values[displayKey] = val;
        if ((state.editingWatch && state.editingWatch.name === displayKey) || writingWatchKeys.has(displayKey)) continue;
        w.latestVal = val;
        w.rawBits = rawBits;
        w.rawHex = rawHex;
        w.quality = batch.quality;
      }
    }
    state.samples.push(point);
    const cutoff = Date.now() - 15 * 1000;
    while (state.samples.length && state.samples[0].t < cutoff) state.samples.shift();
    renderWatchTables();
    scheduleWatchAddressLookups();
  } catch (err) {
    logEvent(`Poll error: ${err}`, "error");
    stopPolling();
  } finally {
    pollInFlight = false;
  }
}

export function startPolling(fromUser = false): void {
  if (state.polling || !state.activeSession) return;
  if (fromUser) userPausedPolling = false;
  lastPollQuality = "valid";
  state.polling = true;
  $("pollToggleBtn").textContent = "⏸";
  const ms = Math.max(50, Math.round(1000 / (Number($("hzSelect").value) || 10)));
  pollOnce();
  state.pollTimer = window.setInterval(pollOnce, ms);
}

export function stopPolling(fromUser = false): void {
  if (fromUser) userPausedPolling = true;
  state.polling = false;
  $("pollToggleBtn").textContent = "▶";
  if (state.pollTimer) { clearInterval(state.pollTimer); state.pollTimer = null; }
}

export async function stopDebugSessionForSwitch(): Promise<boolean> {
  if (!state.activeSession) {
    stopPolling(false);
    return true;
  }
  try {
    const { json } = await api("/api/live/close", {
      method: "POST",
      body: JSON.stringify({ session_id: state.activeSession?.session_id }),
    });
    if (!json.ok) {
      const code = json.error?.code || "";
      if (code !== "ProbeDisconnected" && code !== "SessionStale" && code !== "NotFound") {
        logEvent(`断开旧工程调试会话失败：${json.error?.message || code || "未知错误"}`, "error");
        return false;
      }
    }
  } catch (error) {
    logEvent(`断开旧工程调试会话失败：${error}`, "error");
    return false;
  }
  stopPolling(false);
  setDebugMode(false, null);
  syncFirmwareMatchUi();
  return true;
}

export function renderTuneCards(): void {
  const wrap = $("tuneCards");
  wrap.replaceChildren();
  const rules = state.whitelist.rules || [];
  if (!rules.length) {
    wrap.appendChild(el("div", { class: "meta-box muted small", text: "纯只读会话（未加载白名单）。" }));
    return;
  }
  syncFirmwareMatchUi();
  const fwState = getFirmwareMatchState();
  const fwBlocked = fwState === "mismatch" || fwState === "unverified";
  const writeBlocked = (Boolean(state.activeSession) && !isDebugStateKnown()) || fwBlocked;
  const writeBlockedReason = fwBlocked
    ? "固件尚未匹配或未验证设备标识，仅允许被动观测"
    : "当前目标状态未知，暂不可写入";
  for (const rule of rules) {
    const wv = allWatchVars().find((w) => w.name === rule.symbol);
    const cur = wv && typeof wv.latestVal === "number" ? wv.latestVal : rule.min;
    const num = el("input", { type: "number", step: "any", min: rule.min, max: rule.max, value: String(cur) }) as HTMLInputElement;
    const rng = el("input", { type: "range", min: rule.min, max: rule.max, step: rule.scalar_type === "f32" ? "0.01" : "1", value: String(cur) }) as HTMLInputElement;
    rng.addEventListener("input", () => { num.value = rng.value; });
    num.addEventListener("input", () => { rng.value = num.value; });
    const writeBtn = el("button", {
      type: "button",
      class: "btn btn-xs btn-primary",
      text: "写入…",
      title: writeBlocked ? writeBlockedReason : undefined,
      onclick: () => openTuneConfirm(rule, Number(num.value), wv),
    }) as HTMLButtonElement;
    writeBtn.disabled = writeBlocked;
    wrap.appendChild(el("div", { class: "tune-card" }, [
      el("div", { class: "section-row" }, [el("strong", { class: "mono small", text: rule.symbol }), el("span", { class: "muted small", text: `[${rule.min}, ${rule.max}]` })]),
      el("div", { class: "tune-card-row" }, [rng, num]),
      writeBtn,
    ]));
  }
}

export function openTunePrompt(rule: any, wv: WatchVar): void {
  const input = window.prompt(`修改 ${rule.symbol} (${rule.scalar_type}, [${rule.min}, ${rule.max}], max_step=${rule.max_step}):`, String(wv.latestVal ?? 0));
  if (input === null) return;
  const val = Number(input);
  if (!Number.isFinite(val)) return;
  openTuneConfirm(rule, val, wv);
}

export function openTuneConfirm(rule: any, newValue: number, wv?: WatchVar): void {
  if (!isDebugStateKnown()) {
    logEvent("当前目标状态未知，已禁止热调参写入。", "error");
    return;
  }
  const fwState = getFirmwareMatchState();
  if (fwState === "mismatch" || fwState === "unverified") {
    logEvent("固件尚未匹配或未验证设备标识，仅允许被动观测，已禁止写入。", "error");
    return;
  }
  const opMode = $("tuneOpModeInput")?.value.trim() || undefined;
  state.pendingTune = {
    variable: rule.symbol,
    expect_raw_bits: wv?.rawBits ?? undefined,
    expect_value: wv && typeof wv.latestVal === "number" ? wv.latestVal : undefined,
    new_value: newValue,
    mode: rule.require_coop ? "firmware_cooperative" : "direct_ram",
    operating_mode: opMode,
  };
  $("tuneDialogBody").textContent = [
    `变量:   ${rule.symbol} (${rule.scalar_type})`,
    `当前值: ${state.pendingTune.expect_value ?? "自动回读"} (${wv?.rawHex || "—"})`,
    `目标值: ${newValue}`,
    `模式:   ${opMode || "(未指定)"}`,
    `范围:   [${rule.min}, ${rule.max}] · max_step=${rule.max_step}`,
  ].join("\n");
  ($("tuneDialog") as HTMLDialogElement).showModal();
}

export function addReceipt(r: any): void {
  state.receipts.unshift(r);
  const tbody = $("receiptTableBody");
  tbody.replaceChildren();
  for (const rec of state.receipts.slice(0, 30)) {
    const shortName = rec.variable.split("::").pop() || rec.variable;
    tbody.appendChild(el("tr", {}, [
      el("td", { class: "mono", text: shortName }),
      el("td", { class: "mono", text: `${rec.old_value ?? "—"}→${rec.readback_value ?? "—"}` }),
      el("td", { class: rec.status === "applied" ? "sev-ok" : "sev-error", text: rec.evidence }),
    ]));
  }
}

function resolveDwarfFilePath(dwarfFile: string): string | null {
  if (!dwarfFile) return null;
  const cleaned = dwarfFile.replace(/\\/g, "/");
  const norm = normalizePathKey(dwarfFile);
  const base = cleaned.split("/").pop()?.toLowerCase() || "";

  // 1. Already open tab match
  const tabMatch = state.openTabs.find((t) => {
    const tn = normalizePathKey(t.path);
    const tb = tn.split("\\").pop() || "";
    return tn === norm || tn.endsWith(`\\${norm}`) || (base && tb === base);
  });
  if (tabMatch) return tabMatch.path;

  // 2. Project source file match
  const files: any[] = [];
  for (const t of state.project?.targets || []) {
    for (const g of t.groups || []) {
      for (const f of g.files || []) files.push(f.path || f);
    }
  }
  for (const f of state.project?.source_files || []) files.push(f.path || f);
  for (const fp of files) {
    if (typeof fp !== "string") continue;
    const fn = normalizePathKey(fp);
    const fb = fn.split("\\").pop() || "";
    if (fn === norm || fn.endsWith(`\\${norm}`) || (base && fb === base)) return fp;
  }

  // 3. Absolute path or relative to project base_dir
  if (/^[a-zA-Z]:[\\/]/.test(dwarfFile) || dwarfFile.startsWith("/")) return dwarfFile;
  if (state.project?.base_dir) return `${state.project.base_dir}\\${dwarfFile.replace(/\//g, "\\")}`;
  return dwarfFile;
}

function isPanelVisible(tabId: string): boolean {
  const btn = $(tabId);
  return btn?.getAttribute("aria-selected") === "true" && document.body.dataset.panelOpen !== "false";
}

function parseAddressInput(raw: string): number | null {
  const t = (raw || "").trim();
  if (!t) return null;
  if (t.toUpperCase() === "SP") return state.lastDebugSnapshot?.sp ?? null;
  if (t.toUpperCase() === "PC") return state.lastDebugSnapshot?.pc ?? null;
  if (t.toUpperCase() === "LR") return state.lastDebugSnapshot?.lr ?? null;
  if (/^0x[0-9a-f]+$/i.test(t)) return Number.parseInt(t, 16);
  if (/^\d+$/.test(t)) return Number.parseInt(t, 10);
  const sym = (state.symbolsCache || []).find((s: any) => s.name === t || s.qualified_name === t);
  if (sym && typeof sym.address === "number") return sym.address;
  return null;
}

export async function syncHaltedPcHighlight(frame: any): Promise<void> {
  if (!state.lastDebugSnapshot?.halted || !frame) {
    state.haltedPcLocation = null;
    syncEditorDecorations();
    return;
  }
  if (frame.file && frame.line) {
    const resolved = resolveDwarfFilePath(frame.file);
    if (resolved) {
      state.haltedPcLocation = { path: resolved, line: frame.line };
      await openEditorFile(resolved, frame.line, null, false);
      return;
    }
  }
  state.haltedPcLocation = null;
  syncEditorDecorations();
}

let cslCtxLocal: any = null;
let cslCtxFrameIdx: number | null = null;
let cslCtxSnap: any = null;

function createSvgIcon(kind: "fn" | "param" | "auto"): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", kind === "param" ? "0 0 22 14" : "0 0 14 14");
  svg.setAttribute("width", kind === "param" ? "22" : "14");
  svg.setAttribute("height", "14");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("keil-ico");
  if (kind === "param") svg.classList.add("keil-ico-param");

  const cube = (cx: number, fillTop: string, fillLeft: string, fillRight: string) => {
    const p1 = document.createElementNS(ns, "polygon");
    p1.setAttribute("points", `${cx},2 ${cx + 4},4.5 ${cx},7 ${cx - 4},4.5`);
    p1.setAttribute("fill", fillTop);
    const p2 = document.createElementNS(ns, "polygon");
    p2.setAttribute("points", `${cx - 4},4.5 ${cx},7 ${cx},12 ${cx - 4},9.5`);
    p2.setAttribute("fill", fillLeft);
    const p3 = document.createElementNS(ns, "polygon");
    p3.setAttribute("points", `${cx + 4},4.5 ${cx},7 ${cx},12 ${cx + 4},9.5`);
    p3.setAttribute("fill", fillRight);
    svg.append(p1, p2, p3);
  };

  if (kind === "fn") {
    cube(7, "#c4b5fd", "#7c6fa0", "#5b507a");
  } else if (kind === "auto") {
    cube(7, "#93c5fd", "#3b82f6", "#1d4ed8");
  } else {
    const arr = document.createElementNS(ns, "polygon");
    arr.setAttribute("points", "1,5 6,5 6,3 10,7 6,11 6,9 1,9");
    arr.setAttribute("fill", "#d946ef");
    svg.appendChild(arr);
    cube(15, "#93c5fd", "#3b82f6", "#1d4ed8");
  }
  return svg;
}

function formatLocalDisplayValue(lv: any): string {
  const rawVal = String(lv.value ?? "");
  if (rawVal === "<not in scope>" || rawVal === "<optimized out>") return rawVal;
  const t = String(lv.type_name || "").toLowerCase();
  const isChar = t.includes("char") || t === "uint8_t" || t === "int8_t" || t === "u8" || t === "i8";
  if (isChar && lv.raw_hex) {
    const byte = Number.parseInt(lv.raw_hex, 16) & 0xFF;
    const ch = byte === 0x00 ? "\\0"
      : byte === 0x0A ? "\\n"
        : byte === 0x0D ? "\\r"
          : byte === 0x09 ? "\\t"
            : (byte >= 0x20 && byte <= 0x7E) ? String.fromCharCode(byte) : ".";
    const numStr = state.hexDisplay ? `0x${byte.toString(16).toUpperCase().padStart(2, "0")}` : String(byte);
    return `${numStr} '${ch}'`;
  }
  if (state.hexDisplay && lv.raw_hex) return lv.raw_hex.replace(/^0x/, "0x");
  return rawVal;
}

function formatLocalType(lv: any): string {
  return lv.is_param ? `param - ${lv.type_name}` : `auto - ${lv.type_name}`;
}

let periodicDebugInFlight = false;
let periodicDebugFailures = 0;

export function syncPeriodicDebugTimer(): void {
  if (state.periodicDebugTimer) {
    clearInterval(state.periodicDebugTimer);
    state.periodicDebugTimer = null;
  }
  const hasArmedBreakpoints = (state.boundBreakpoints?.length ?? 0) > 0
    || state.sourceBreakpoints.size > 0
    || (state.breakpointConfigs || []).some((c) => c.enabled);
  const hasAdvancedBp = (state.boundBreakpoints || []).some((b) =>
    b.enabled !== false && (b.kind === "watchpoint" || Boolean(b.condition) || (b.hit_count_target || 1) > 1),
  );
  const alreadyHalted = state.lastDebugSnapshot?.halted === true;
  if (!state.activeSession || (!state.periodicWindowUpdate && (!hasArmedBreakpoints || alreadyHalted))) {
    return;
  }
  const intervalMs = hasAdvancedBp ? 100 : state.periodicWindowUpdate ? 500 : 350;
  state.periodicDebugTimer = window.setInterval(async () => {
    if (!state.activeSession || periodicDebugInFlight) return;
    const armed = (state.boundBreakpoints?.length ?? 0) > 0
      || state.sourceBreakpoints.size > 0
      || (state.breakpointConfigs || []).some((c) => c.enabled);
    const haltedNow = state.lastDebugSnapshot?.halted === true;
    if (!state.periodicWindowUpdate && (!armed || haltedNow)) return;
    periodicDebugInFlight = true;
    try {
      const sidQs = state.activeSession?.session_id ? `?session_id=${encodeURIComponent(state.activeSession.session_id)}` : "";
      const { json } = await api(`/api/debug/state${sidQs}`);
      if (!json.ok || !json.data) {
        periodicDebugFailures += 1;
        if (periodicDebugFailures >= 3) updateRunControls();
        return;
      }
      periodicDebugFailures = 0;
      const cur = state.lastDebugSnapshot;
      const next = json.data;
      const hasLogs = Array.isArray(next.breakpoint_logs) && next.breakpoint_logs.length > 0;
      const changed = !cur
        || cur.halted !== next.halted
        || cur.pc !== next.pc
        || cur.halt_call_count !== next.halt_call_count
        || hasLogs;
      if (changed) renderDebugSnapshot(next);
    } catch {
      periodicDebugFailures += 1;
      if (periodicDebugFailures >= 3) updateRunControls();
    } finally {
      periodicDebugInFlight = false;
    }
  }, intervalMs);
}

export function renderCallStackLocals(snap: any): void {
  const csBody = $("callStackBody");
  if (!csBody) return;
  csBody.replaceChildren();

  if (!snap || !snap.halted) {
    csBody.appendChild(el("tr", {}, [
      el("td", {
        class: "muted small",
        colspan: "3",
        text: "<target running — click Halt to view Call Stack + Locals>",
      }),
    ]));
    return;
  }

  const frames = snap.call_stack || [];
  if (!frames.length) {
    csBody.appendChild(el("tr", {}, [
      el("td", { class: "muted small", colspan: "3", text: "<no stack frames>" }),
    ]));
    return;
  }

  const openMenuAt = (e: MouseEvent, mode: "frame" | "local", frameIdx: number | null, lv: any) => {
    e.preventDefault();
    e.stopPropagation();
    const menu = $("cslContextMenu") as HTMLElement | null;
    if (!menu) return;
    cslCtxSnap = snap;
    cslCtxFrameIdx = frameIdx;
    cslCtxLocal = lv;
    const fg = $("cslCtxFrameGroup");
    const lg = $("cslCtxLocalGroup");
    if (fg) fg.hidden = mode !== "frame";
    if (lg) lg.hidden = mode !== "local";
    if (mode === "frame" && frameIdx !== null) {
      const callerBtn = $("cslCtxCallerBtn") as HTMLButtonElement | null;
      if (callerBtn) callerBtn.disabled = frameIdx + 1 >= frames.length;
    }
    if (mode === "local" && lv) {
      const memBtn = $("cslCtxMemoryBtn") as HTMLButtonElement | null;
      if (memBtn) memBtn.disabled = lv.address === null || lv.address === undefined;
    }
    const hexChk = $("cslCtxHexCheck");
    if (hexChk) hexChk.textContent = state.hexDisplay ? "✓" : "";
    menu.style.left = `${Math.max(4, Math.min(e.clientX, window.innerWidth - 220))}px`;
    menu.style.top = `${Math.max(4, Math.min(e.clientY, window.innerHeight - 180))}px`;
    try { (menu as any).showPopover(); } catch { /* ignore */ }
  };

  frames.forEach((f: any, idx: number) => {
    const locals: any[] = f.locals || [];
    const hasLocals = locals.length > 0;
    const isExpanded = state.expandedFrames.has(idx);
    const fnLabel = f.symbol
      ? (f.offset ? `${f.symbol}+0x${f.offset.toString(16)}` : f.symbol)
      : "<unknown>";
    const locSuffix = f.file && f.line ? ` (${f.file.split(/[\\/]/).pop()}:${f.line})` : "";
    const pcHex = `0x${(f.pc || 0).toString(16).toUpperCase().padStart(8, "0")}`;
    const sigText = f.signature || "void f()";

    const toggleEl = hasLocals
      ? el("button", {
          type: "button",
          class: "keil-tree-toggle",
          text: isExpanded ? "−" : "+",
          "aria-expanded": isExpanded ? "true" : "false",
          "aria-label": `${isExpanded ? "折叠" : "展开"} ${fnLabel} 局部变量`,
          onclick: (e: Event) => {
            e.stopPropagation();
            if (state.expandedFrames.has(idx)) state.expandedFrames.delete(idx);
            else state.expandedFrames.add(idx);
            renderCallStackLocals(snap);
          },
        })
      : el("span", { class: "keil-tree-spacer", "aria-hidden": "true" });

    const frameRowClass = [
      "keil-csl-frame",
      idx === 0 ? "active-frame" : "",
      idx === state.selectedFrameIndex ? "selected" : "",
    ].filter(Boolean).join(" ");

    const tr = el("tr", {
      class: frameRowClass,
      title: `${fnLabel} @ ${pcHex}${locSuffix}`,
      onclick: async () => {
        state.selectedFrameIndex = idx;
        csBody.querySelectorAll("tr.keil-csl-frame").forEach((r: Element, ri: number) => {
          r.classList.toggle("selected", ri === idx);
        });
        await syncHaltedPcHighlight(f);
        if (isPanelVisible("btab-disasm")) await refreshDisassembly(f.pc);
      },
      ondblclick: () => {
        if (!hasLocals) return;
        if (state.expandedFrames.has(idx)) state.expandedFrames.delete(idx);
        else state.expandedFrames.add(idx);
        renderCallStackLocals(snap);
      },
      oncontextmenu: (e: MouseEvent) => openMenuAt(e, "frame", idx, null),
    }, [
      el("td", {}, [
        el("div", { class: "keil-tree-cell" }, [
          toggleEl,
          createSvgIcon("fn"),
          el("span", { class: "keil-tree-label mono keil-name-highlight", text: fnLabel }),
        ]),
      ]),
      el("td", {
        class: "mono small",
        text: pcHex,
        title: `${pcHex}${locSuffix}`,
      }),
      el("td", { class: "muted small mono", text: sigText, title: sigText }),
    ]);
    csBody.appendChild(tr);

    if (isExpanded && hasLocals) {
      locals.forEach((lv: any, lIdx: number) => {
        const isLast = lIdx === locals.length - 1;
        const valStr = formatLocalDisplayValue(lv);
        const isMutedVal = valStr === "<not in scope>" || valStr === "<optimized out>";
        csBody.appendChild(el("tr", {
          class: "keil-csl-local",
          oncontextmenu: (e: MouseEvent) => openMenuAt(e, "local", idx, lv),
        }, [
          el("td", { title: `${lv.name} (${lv.location})` }, [
            el("div", { class: "keil-tree-cell" }, [
              el("span", { class: "keil-tree-branch", text: isLast ? "└" : "├", "aria-hidden": "true" }),
              createSvgIcon(lv.is_param ? "param" : "auto"),
              el("span", { class: "keil-tree-label mono", text: lv.name }),
            ]),
          ]),
          el("td", {
            class: isMutedVal ? "mono small keil-opt-out" : "mono small",
            text: valStr,
            title: lv.raw_hex ? `${lv.value} (${lv.raw_hex})` : String(valStr),
          }),
          el("td", {
            class: "muted small mono",
            text: formatLocalType(lv),
            title: lv.location || lv.type_name,
          }),
        ]));
      });
    }
  });
}

let skipLiveImpactPromptForSession = false;
let lastKnownState: boolean | null = null;

export function resetLiveImpactPromptState(): void {
  skipLiveImpactPromptForSession = false;
  lastKnownState = null;
  lastPollQuality = "valid";
  memAddrUserEdited = false;
}

export function isDebugStateKnown(): boolean {
  return Boolean(
    state.activeSession
    && state.lastDebugSnapshot
    && typeof state.lastDebugSnapshot.halted === "boolean",
  );
}

function isLiveModeRunning(): boolean {
  if (!state.activeSession || state.lastDebugSnapshot?.halted === true) return false;
  return state.debugStartMode === "live"
    || state.activeSession?.state === "live_read_only"
    || state.activeSession?.state === "live_tune_authorized";
}

function confirmLiveImpact(kind: "halt" | "reset_halt" | "reset_run"): Promise<boolean> {
  if (!isLiveModeRunning() || skipLiveImpactPromptForSession) return Promise.resolve(true);
  const dialog = $("liveImpactDialog") as HTMLDialogElement | null;
  const titleEl = $("live-impact-title");
  const bodyEl = $("liveImpactBody");
  const confirmBtn = $("liveImpactConfirmBtn");
  const skipChk = $("liveImpactSkipChk") as HTMLInputElement | null;
  if (!dialog || !titleEl || !bodyEl || !confirmBtn) return Promise.resolve(true);

  if (kind === "halt") {
    titleEl.textContent = "确认在 Live 模式下暂停 MCU？";
    confirmBtn.textContent = "确认暂停核心";
    bodyEl.textContent = [
      "当前处于非侵入式 Live 运行态，暂停核心将产生以下影响：",
      "1. CPU 执行立即停止，实时控制环/PWM/外设中断循环会停顿。",
      "2. 若固件启用了看门狗，长时间停核可能触发看门狗复位。",
      "3. 会话将切换为停核调试（halt_count +1），需手动点击“继续”恢复运行。",
    ].join("\n");
  } else {
    const isHalt = kind === "reset_halt";
    titleEl.textContent = "确认在 Live 模式下复位 MCU？";
    confirmBtn.textContent = isHalt ? "确认复位并停核" : "确认复位并运行";
    bodyEl.textContent = [
      "当前处于非侵入式 Live 运行态，复位 MCU 将产生以下影响：",
      "1. 正在运行的固件将立即重启，RAM 运行状态与外设寄存器将被重置。",
      "2. 当前热调参授权（live_tune_authorized）及未消费授权将被立即吊销。",
      "3. 若设备连接电机或执行机构，请先确认复位不会造成机械或电气风险。",
      isHalt
        ? "4. 复位后核心保持停机状态，工具将尝试恢复硬件断点。"
        : "4. 复位后核心将继续运行，工具将尝试恢复硬件断点。",
    ].join("\n");
  }

  if (skipChk) skipChk.checked = false;
  dialog.returnValue = "";
  return new Promise<boolean>((resolve) => {
    dialog.addEventListener("close", () => {
      const val = dialog.returnValue;
      dialog.returnValue = "";
      const accepted = val === "confirm";
      if (accepted && skipChk?.checked) {
        skipLiveImpactPromptForSession = true;
      }
      resolve(accepted);
    }, { once: true });
    dialog.showModal();
  });
}

function reportDebugWarnings(warnings: unknown): number {
  if (!Array.isArray(warnings) || !warnings.length) return 0;
  openOutputPanel();
  for (const w of warnings) {
    const msg = String(w);
    logEvent(msg, "error");
    appendOutputLine(`[${tsNow()}] *** WARNING: ${msg} ***`);
  }
  return warnings.length;
}

export function updateRunControls(halted?: boolean): void {
  const haltBtn = $("dbgHaltBtn") as HTMLButtonElement | null;
  const tbResetBtn = $("dbgToolbarResetBtn") as HTMLButtonElement | null;
  const resetBtn = $("dbgResetBtn") as HTMLButtonElement | null;
  const liveRunning = Boolean(state.activeSession)
    && halted === false
    && (state.debugStartMode === "live"
      || state.activeSession?.state === "live_read_only"
      || state.activeSession?.state === "live_tune_authorized");
  if (haltBtn) {
    haltBtn.disabled = halted !== false;
    haltBtn.title = liveRunning
      ? "暂停执行并停核 (F6) — Live 模式下会中断控制循环并切换为停核调试"
      : "暂停执行并停核，保持调试连接 (F6)";
  }
  if (tbResetBtn) {
    tbResetBtn.title = liveRunning
      ? "复位并停核 (Ctrl+Shift+F5) — Live 模式下会重启 MCU 并吊销热调参授权"
      : "复位并停核 (Ctrl+Shift+F5)";
  }
  if (resetBtn) {
    resetBtn.title = liveRunning
      ? "复位并停核 (Ctrl+Shift+F5) — Live 模式下会重启 MCU 并吊销热调参授权"
      : "复位并停核 (Ctrl+Shift+F5)";
  }
  for (const id of ["dbgContinueBtn", "dbgStepInBtn", "dbgStepOverBtn", "dbgStepOutBtn", "dbgStepBtn"]) {
    $(id).disabled = halted !== true;
  }
  const rtcBtn = $("dbgRunToCursorBtn") as HTMLButtonElement | null;
  if (rtcBtn) rtcBtn.disabled = halted === undefined || !state.activeSession;
  $("modeBadge").textContent = halted === undefined ? "UNKNOWN" : halted ? "HALTED" : "LIVE";
  if (halted === undefined) {
    state.lastDebugSnapshot = null;
    $("dbgModeBadge").textContent = "状态未知";
  }
  const knownNow = halted !== undefined;
  if (knownNow !== lastKnownState) {
    lastKnownState = knownNow;
    renderWatchTables();
    renderTuneCards();
  }
}

export function renderDebugSnapshot(snap: any): void {
  if (!snap) return;
  state.lastDebugSnapshot = snap;
  updateRunControls(snap.halted);
  state.boundBreakpoints = snap.breakpoint_details || [];
  state.selectedFrameIndex = 0;

  const frames = snap.call_stack || [];
  const nextExpanded = new Set<number>();
  for (const idx of state.expandedFrames) {
    if (idx < frames.length) nextExpanded.add(idx);
  }
  if (frames.length > 0) nextExpanded.add(0);
  state.expandedFrames = nextExpanded;

  $("dbgModeBadge").textContent = snap.halted
    ? `HALTED${snap.pc != null ? ` @ 0x${snap.pc.toString(16).padStart(8, "0")}` : ""} (cnt=${snap.halt_call_count})`
    : `LIVE (halt=${snap.halt_call_count})`;
  if (!state.isBuilding && $("buildOutputStatus")) {
    $("buildOutputStatus").textContent = snap.halted ? "Debug halted" : "Debug live";
  }
  $("haltStatus").textContent = `Halt: ${snap.halt_call_count}`;

  if (Array.isArray(snap.breakpoint_logs) && snap.breakpoint_logs.length) {
    for (const line of snap.breakpoint_logs) {
      appendOutputLine(`[${tsNow()}] ${line}`);
      logEvent(line, "info");
    }
  }
  if (snap.stop_reason === "watchpoint" || snap.stop_reason === "conditional_breakpoint") {
    logEvent(`Stopped by ${snap.stop_reason}${snap.pc != null ? ` @ 0x${snap.pc.toString(16).padStart(8, "0")}` : ""}`, "info");
  }
  renderCallStackLocals(snap);
  renderBreakpointsList(snap.breakpoints || [], snap.breakpoint_details || []);
  window.__mcuOnBreakpointsUpdated?.();
  syncPeriodicDebugTimer();

  const regsGrid = $("coreRegsGrid");
  regsGrid.replaceChildren();
  if (snap.registers) {
    const regEntries: Array<[string, number]> = [
      ["PC", snap.registers.pc], ["LR", snap.registers.lr],
      ["SP", snap.registers.sp], ["xPSR", snap.registers.xpsr],
      ...(snap.registers.r || []).map((v: number, i: number) => [`R${i}`, v] as [string, number]),
    ];
    const nextMap: Record<string, number> = {};
    for (const [k, v] of regEntries) {
      const u = v >>> 0;
      nextMap[k] = u;
      const changed = state.prevRegisters !== null && state.prevRegisters[k] !== u;
      regsGrid.appendChild(el("div", {
        class: changed ? "reg-changed" : "",
        text: `${k}: 0x${u.toString(16).padStart(8, "0")}`,
      }));
    }
    state.prevRegisters = nextMap;
  } else {
    state.prevRegisters = null;
    regsGrid.appendChild(el("div", { class: "muted", text: "运行中（点击 Halt 读取寄存器）" }));
  }

  // Highlight halted PC line in Monaco editor (or clear when running)
  if (snap.halted) {
    syncHaltedPcHighlight(frames[0]);
  } else {
    state.haltedPcLocation = null;
    syncEditorDecorations();
  }

  if (isPanelVisible("btab-disasm")) refreshDisassembly();
  if (isPanelVisible("btab-memory")) refreshMemoryDump();
}

export async function refreshDisassembly(addrOverride?: number | null): Promise<void> {
  if (!state.activeSession) return;
  const body = $("disasmBody");
  if (!body) return;
  const raw = $("disasmAddrInput")?.value.trim() || "";
  const parsedAddr = addrOverride !== undefined && addrOverride !== null
    ? addrOverride
    : parseAddressInput(raw);
  const sidParam = state.activeSession?.session_id
    ? `&session_id=${encodeURIComponent(state.activeSession.session_id)}`
    : "";
  const qs = (parsedAddr !== null ? `?address=0x${parsedAddr.toString(16)}&count=48` : "?count=48") + sidParam;
  const { json } = await api(`/api/debug/disasm${qs}`);
  if (!json.ok) {
    $("disasmStatusLabel").textContent = json.error?.message || "读取失败";
    return;
  }
  const { base_address, pc, instructions } = json.data;
  $("disasmStatusLabel").textContent = `0x${(base_address || 0).toString(16).padStart(8, "0")} · ${(instructions || []).length} 条`;
  const bpSet = new Set<number>(state.lastDebugSnapshot?.breakpoints || []);
  body.replaceChildren();
  for (const ins of instructions || []) {
    const isPc = pc != null && ins.address === pc;
    const hasBp = bpSet.has(ins.address);
    const srcParts: string[] = [];
    if (ins.symbol) srcParts.push(`<${ins.symbol}>`);
    if (ins.file && ins.line) srcParts.push(`${ins.file.split(/[\\/]/).pop()}:${ins.line}`);
    const bpBtn = el("button", {
      type: "button",
      class: hasBp ? "disasm-bp-btn active" : "disasm-bp-btn",
      text: hasBp ? "●" : "○",
      title: hasBp ? "清除断点" : "设置断点",
      onclick: async () => {
        const { json: bpRes } = await api("/api/debug/breakpoint", {
          method: "POST",
          body: JSON.stringify({
            session_id: state.activeSession?.session_id,
            action: hasBp ? "clear" : "set",
            address: ins.address,
          }),
        });
        if (bpRes.ok) renderDebugSnapshot(bpRes.data);
      },
    });
    body.appendChild(el("tr", { class: isPc ? "disasm-pc-row" : "" }, [
      el("td", {}, [bpBtn]),
      el("td", { text: `${isPc ? "▶ " : ""}0x${ins.address.toString(16).padStart(8, "0")}` }),
      el("td", { class: "muted", text: ins.bytes_hex }),
      el("td", { text: `${ins.mnemonic}${ins.operands ? ` ${ins.operands}` : ""}` }),
      el("td", { class: "disasm-src-hint small", text: srcParts.join(" ") }),
    ]));
  }
}

function resolveDefaultMemoryAddress(): number {
  if (typeof state.lastDebugSnapshot?.sp === "number" && state.lastDebugSnapshot.sp > 0) {
    return (state.lastDebugSnapshot.sp >>> 0) & ~0xF;
  }
  const watchRam = allWatchVars().find((w) => typeof w.address === "number" && w.address >= 0x2000_0000 && w.address < 0x4000_0000);
  if (watchRam && typeof watchRam.address === "number") {
    return (watchRam.address >>> 0) & ~0xF;
  }
  const symRam = (state.symbolsCache || []).find((s: any) => typeof s.address === "number" && s.address >= 0x2000_0000 && s.address < 0x4000_0000);
  if (symRam && typeof symRam.address === "number") {
    return (symRam.address >>> 0) & ~0xF;
  }
  return 0x2000_0000;
}

export async function refreshMemoryDump(addrOverride?: number | null): Promise<void> {
  if (!state.activeSession) return;
  const body = $("memDumpBody");
  if (!body) return;
  const inp = $("memAddrInput") as HTMLInputElement | null;
  let addr: number;
  if (addrOverride !== undefined && addrOverride !== null) {
    addr = addrOverride;
  } else if (!memAddrUserEdited) {
    addr = resolveDefaultMemoryAddress();
    if (inp) inp.value = `0x${addr.toString(16).padStart(8, "0")}`;
  } else {
    const raw = inp?.value.trim() || "";
    addr = parseAddressInput(raw) ?? resolveDefaultMemoryAddress();
  }
  const length = Number($("memLenSelect")?.value) || 256;
  const width = Number($("memWidthSelect")?.value) || 8;
  const sidParam = state.activeSession?.session_id
    ? `&session_id=${encodeURIComponent(state.activeSession.session_id)}`
    : "";
  const { json } = await api(`/api/debug/memory?address=0x${addr.toString(16)}&length=${length}${sidParam}`);
  if (!json.ok) {
    $("memRegionBadge").textContent = json.error?.message || "读取失败";
    return;
  }
  const data = json.data;
  const bytes: number[] = data.bytes || [];
  $("memRegionBadge").textContent = `${data.region_name || data.region_kind || "unknown"} · ${bytes.length} B`;

  const prev = state.prevMemoryDump && state.prevMemoryDump.address === data.address
    ? state.prevMemoryDump.bytes
    : null;
  body.replaceChildren();
  for (let off = 0; off < bytes.length; off += 16) {
    const rowAddr = data.address + off;
    const hexCell = el("td", { class: "mem-hex-cell" });
    const asciiChars: string[] = [];
    const chunk = bytes.slice(off, off + 16);

    if (width === 32) {
      for (let i = 0; i < chunk.length; i += 4) {
        const b0 = chunk[i] ?? 0;
        const b1 = chunk[i + 1] ?? 0;
        const b2 = chunk[i + 2] ?? 0;
        const b3 = chunk[i + 3] ?? 0;
        const word = ((b3 << 24) | (b2 << 16) | (b1 << 8) | b0) >>> 0;
        const changed = prev !== null && [0, 1, 2, 3].some((k) => prev[off + i + k] !== bytes[off + i + k]);
        hexCell.appendChild(el("span", {
          class: changed ? "mem-changed" : "",
          text: `${word.toString(16).padStart(8, "0")} `,
        }));
      }
    } else if (width === 16) {
      for (let i = 0; i < chunk.length; i += 2) {
        const b0 = chunk[i] ?? 0;
        const b1 = chunk[i + 1] ?? 0;
        const hw = ((b1 << 8) | b0) & 0xFFFF;
        const changed = prev !== null && (prev[off + i] !== bytes[off + i] || prev[off + i + 1] !== bytes[off + i + 1]);
        hexCell.appendChild(el("span", {
          class: changed ? "mem-changed" : "",
          text: `${hw.toString(16).padStart(4, "0")} `,
        }));
      }
    } else {
      for (let i = 0; i < chunk.length; i++) {
        const changed = prev !== null && prev[off + i] !== chunk[i];
        hexCell.appendChild(el("span", {
          class: changed ? "mem-changed" : "",
          text: `${chunk[i].toString(16).padStart(2, "0")}${i === 7 ? "  " : " "}`,
        }));
      }
    }

    for (const b of chunk) asciiChars.push(b >= 0x20 && b <= 0x7E ? String.fromCharCode(b) : ".");
    body.appendChild(el("tr", {}, [
      el("td", { class: "muted", text: `0x${rowAddr.toString(16).padStart(8, "0")}` }),
      hexCell,
      el("td", { class: "mem-ascii-cell", text: asciiChars.join("") }),
    ]));
  }
  state.prevMemoryDump = { address: data.address, bytes };
}

function watchSymbol(name: string) {
  return state.symbolsCache.find((s: any) => s.qualified_name === name || s.name === name)
    ?? { name, address: null, scalar_type: "?" };
}

export async function addSelectedVarToWatch(channel: 1 | 2 | "both"): Promise<void> {
  if (!state.activeSession) return;
  const expr = getSelectedVariableExpression();
  if (!expr) {
    logEvent("请先选中单个变量名再添加到 Watch 通道。", "error");
    return;
  }
  const sym = (await resolveSymbolFromElf(expr)) ?? watchSymbol(expr);

  if (channel === "both") {
    addWatch(1, sym);
    addWatch(2, sym);
    logEvent(`Added '${sym.name}' to Watch 1 & Watch 2`, "ok");
  } else {
    addWatch(channel, sym);
    logEvent(`Added '${sym.name}' to Watch ${channel}`, "ok");
  }
  pollOnce();
}

let debugActionInFlight = false;

export type DebugActionKind = "halt" | "continue" | "step_over" | "step_in" | "step_out" | "step";

export async function runDebugAction(action: DebugActionKind): Promise<void> {
  if (!state.activeSession) {
    logEvent("请先启动调试会话 (Ctrl+F5)。", "info");
    return;
  }
  if (!isDebugStateKnown()) {
    logEvent("当前目标状态未知（探针读取失败或未就绪），已禁止执行停核/单步控制，请先刷新状态、复位或重连。", "error");
    return;
  }
  if (action === "halt") {
    if (state.lastDebugSnapshot?.halted === true) return;
    if (!(await confirmLiveImpact("halt"))) return;
  } else if (state.lastDebugSnapshot?.halted === false) {
    logEvent("目标正在运行，请先暂停 (F6) 或等待命中断点后再单步调试。", "info");
    return;
  }
  if (debugActionInFlight) return;

  const endpointMap: Record<DebugActionKind, { url: string; payload: Record<string, any> }> = {
    halt: { url: "/api/debug/halt", payload: {} },
    continue: { url: "/api/debug/continue", payload: {} },
    step_over: { url: "/api/debug/step_over", payload: {} },
    step_in: { url: "/api/debug/step_in", payload: { source_level: true } },
    step_out: { url: "/api/debug/step_out", payload: {} },
    step: { url: "/api/debug/step", payload: {} },
  };

  debugActionInFlight = true;
  try {
    const spec = endpointMap[action];
    const { json } = await api(spec.url, {
      method: "POST",
      body: JSON.stringify({ ...spec.payload, session_id: state.activeSession?.session_id }),
    });
    if (json.ok) {
      renderDebugSnapshot(json.data);
      reportDebugWarnings(json.data?.warnings);
      if ((action === "step_over" || action === "step_out") && json.data?.halted === false) {
        logEvent("单步等待超时，目标仍在运行（可按 F6 暂停）。", "info");
      }
    } else {
      const msg = `Debug action failed (${action}): ${json.error?.code || ""} ${json.error?.message || "error"}`;
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
    }
  } finally {
    debugActionInFlight = false;
  }
}

export async function runToCursorLine(): Promise<void> {
  if (!state.activeSession) {
    logEvent("请先启动调试会话 (Ctrl+F5)。", "info");
    return;
  }
  if (!isDebugStateKnown()) {
    logEvent("当前目标状态未知（探针读取失败或未就绪），已禁止执行停核/单步控制，请先刷新状态、复位或重连。", "error");
    return;
  }
  if (debugActionInFlight) return;
  const ed = getMonacoEditor();
  const pos = ed?.getPosition();
  const file = state.activeTabPath;
  const line = pos?.lineNumber;
  if (!file || !line) {
    logEvent("请先在编辑器中打开源码文件并将光标定位到目标行。", "info");
    return;
  }
  debugActionInFlight = true;
  try {
    const { json } = await api("/api/debug/run_to_line", {
      method: "POST",
      body: JSON.stringify({ session_id: state.activeSession?.session_id, file, line }),
    });
    if (json.ok) {
      renderDebugSnapshot(json.data);
      reportDebugWarnings(json.data?.warnings);
      if (json.data?.halted === false) {
        logEvent("运行到光标行等待超时，目标仍在运行（可按 F6 暂停）。", "info");
      }
    } else {
      const msg = `Run to Cursor failed: ${json.error?.code || ""} ${json.error?.message || "error"}`;
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
    }
  } finally {
    debugActionInFlight = false;
  }
}

export async function debugReset(halt = true): Promise<void> {
  if (!state.activeSession) return;
  if (!(await confirmLiveImpact(halt ? "reset_halt" : "reset_run"))) return;
  const { json } = await api("/api/debug/reset", {
    method: "POST",
    body: JSON.stringify({ session_id: state.activeSession?.session_id, halt }),
  });
  if (json.ok) {
    renderDebugSnapshot(json.data);
    const warnCount = reportDebugWarnings(json.data?.warnings);
    await refreshLiveStatus();
    if (!state.lastDebugSnapshot) {
      const msg = "Target MCU reset issued, but post-reset state read failed";
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
      return;
    }
    const haltedAfter = state.lastDebugSnapshot.halted;
    const pc = state.lastDebugSnapshot.pc ?? json.data?.pc;
    const pcHex = pc != null ? ` @ 0x${pc.toString(16).toUpperCase().padStart(8, "0")}` : "";
    const level = warnCount > 0 ? "error" : "ok";
    const suffix = warnCount > 0 ? ` (${warnCount} warning(s))` : "";
    logEvent(
      haltedAfter ? `Target MCU reset (halted${pcHex})${suffix}` : `Target MCU reset & running${suffix}`,
      level,
    );
  } else {
    updateRunControls();
    const msg = `Reset failed: ${json.error?.code || ""} ${json.error?.message || "error"}`;
    logEvent(msg, "error");
    appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
  }
}

export async function syncSourceBreakpointsToTarget(): Promise<void> {
  if (!state.activeSession) return;
  let lastSnap: any = null;
  let boundCount = 0;
  for (const [key, set] of Array.from(state.sourceBreakpoints.entries())) {
    const openTab = state.openTabs.find((t) => normalizePathKey(t.path) === key);
    const filePath = openTab?.path || key;
    const baseName = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
    for (const ln of Array.from(set)) {
      const cfg = getSavedConfigForSource(filePath, ln);
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession?.session_id,
          action: "set",
          file: filePath,
          line: ln,
          condition: cfg?.condition || undefined,
          hit_count_target: cfg?.hit_count_target || undefined,
          command: cfg?.command || undefined,
          enabled: cfg ? cfg.enabled : true,
        }),
      });
      if (json.ok) {
        lastSnap = json.data;
        boundCount += 1;
        const details: any[] = json.data?.breakpoint_details || [];
        const snapped = details.find((b: any) => {
          const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
          return bf === baseName && b.requested_line === ln && b.line && b.line !== ln;
        });
        if (snapped) {
          const s = state.sourceBreakpoints.get(key);
          if (s) {
            s.delete(ln);
            s.add(snapped.line);
          }
          logEvent(`BP snapped from line ${ln} → ${snapped.line} (0x${snapped.address.toString(16).padStart(8, "0")})`, "info");
        } else {
          const bound = details.find((b: any) => {
            const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
            return bf === baseName && (b.line === ln || b.requested_line === ln);
          });
          if (bound) {
            logEvent(`BP bound: ${baseName}:${bound.line ?? ln} @ 0x${bound.address.toString(16).padStart(8, "0")}`, "ok");
          }
        }
      } else {
        logEvent(`Sync BP ${filePath}:${ln} failed: ${json.error?.message || "no line mapping"}`, "error");
      }
    }
  }
  for (const cfg of state.breakpointConfigs || []) {
    if (cfg.kind !== "watchpoint") continue;
    const { json } = await api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession?.session_id,
        action: "set",
        kind: "watchpoint",
        expression: cfg.expression,
        condition: cfg.condition || undefined,
        hit_count_target: cfg.hit_count_target || undefined,
        command: cfg.command || undefined,
        access: cfg.access || "write",
        size: cfg.size || 1,
        size_unit: cfg.size_unit || "bytes",
        enabled: cfg.enabled,
      }),
    });
    if (json.ok) {
      lastSnap = json.data;
      boundCount += 1;
    } else {
      logEvent(`Sync watchpoint ${cfg.expression} failed: ${json.error?.message || "error"}`, "error");
    }
  }
  if (lastSnap) renderDebugSnapshot(lastSnap);
  syncEditorDecorations();
  syncPeriodicDebugTimer();
  if (boundCount > 0) {
    appendOutputLine(`*** Synced ${boundCount} breakpoint(s)/watchpoint(s) to target ***`);
  }
}

let debugConnectInFlight = false;

export async function startDebugSession(modeOverride?: DebugStartMode): Promise<void> {
  if (debugConnectInFlight || state.activeSession) return;
  if (!state.availableProbes.length) {
    await refreshProbeDropdowns();
  }
  const eff = resolveEffectiveRunConfig();
  const mode: DebugStartMode = modeOverride || state.debugStartMode || "live";
  const halt_on_connect = mode === "halt";
  const reset_on_connect = halt_on_connect && eff.reset_on_connect !== false;
  if (!eff.probe_serial || !eff.chip || !eff.elf_path) {
    logEvent("缺少探针、芯片或 ELF 路径，请在目标选项 -> Debug 中配置。", "error");
    await openTargetOptions("opt-tab-debug");
    return;
  }
  const body = {
    probe_serial: eff.probe_serial,
    chip: eff.chip,
    elf_path: eff.elf_path,
    whitelist_path: eff.whitelist_path || undefined,
    halt_on_connect,
    reset_on_connect,
  };
  debugConnectInFlight = true;
  const toggleBtn = $("debugToggleBtn") as HTMLButtonElement | null;
  if (toggleBtn) toggleBtn.disabled = true;
  try {
    openOutputPanel();
    appendOutputLine(
      halt_on_connect
        ? (reset_on_connect
            ? `[${tsNow()}] *** Starting Halted Debug (SWD Reset & Halt) ***`
            : `[${tsNow()}] *** Starting Halted Debug (SWD Attach + Halt) ***`)
        : `[${tsNow()}] *** Starting Live Debug (Non-Intrusive SWD, Halt=0) ***`,
    );
    appendOutputLine(`Probe: ${body.probe_serial} | Chip: ${body.chip}`);
    appendOutputLine(`ELF/AXF: ${body.elf_path}`);
    appendOutputLine(`Whitelist: ${body.whitelist_path || "(Read-Only Mode)"}`);
    $("buildOutputStatus").textContent = "Connecting…";

    const { json } = await api("/api/live/open", { method: "POST", body: JSON.stringify(body) });
    if (!json.ok) {
      appendOutputLine(`*** Debug FAILED: ${json.error?.code || ""} ${json.error?.message || "unknown"} ***`);
      $("buildOutputStatus").textContent = "Debug failed";
      logEvent(`Connect failed: ${json.error?.message || "unknown"}`, "error");
      return;
    }
    state.elfPath = body.elf_path;
    const d = json.data;
    appendOutputLine(`*** Debug CONNECTED: mode=${mode}, state=${d.state}, halt_count=${d.halt_call_count}, identity=${d.identity_source || "none"} ***`);
    $("buildOutputStatus").textContent = halt_on_connect ? "Debug halted" : "Debug live";
    logEvent(`Debug started (${mode}): ${d.state} (${d.probe_serial})`, "ok");
    userPausedPolling = false;
    resetLiveImpactPromptState();
    await refreshLiveStatus();
    await loadSymbols();
    await refreshAllWatchSymbols(true);
    await syncSourceBreakpointsToTarget();
    startPolling();
    await refreshMemoryUsage();
    if (halt_on_connect) activateTab("rtab-callstack");
  } finally {
    debugConnectInFlight = false;
    if (toggleBtn) toggleBtn.disabled = false;
  }
}

export function initDebugEvents(): void {
  window.__mcuOnAddWatchChannel = (channel) => addSelectedVarToWatch(channel);
  window.__mcuOnBreakpointChanged = () => syncPeriodicDebugTimer();
  registerBreakpointsDialogCallbacks(
    (snap) => renderDebugSnapshot(snap),
    () => {
      syncEditorDecorations();
      renderBreakpointsList();
      syncPeriodicDebugTimer();
    },
  );

  $("tuneDialog").addEventListener("close", async () => {
    const val = $("tuneDialog").returnValue;
    $("tuneDialog").returnValue = "";
    const req = state.pendingTune;
    state.pendingTune = null;
    if (val !== "confirm" || !req) return;
    if (!isDebugStateKnown()) {
      logEvent("当前目标状态未知，已禁止热调参写入。", "error");
      return;
    }
    const { json } = await api("/api/live/tune", { method: "POST", body: JSON.stringify(req) });
    if (!json.ok) {
      logEvent(`Tune rejected: ${json.error?.code || ""} ${json.error?.message || ""}`, "error");
      return;
    }
    addReceipt(json.data);
    logEvent(`Tune ${json.data.status}: ${json.data.variable} → ${json.data.readback_value}`, "ok");
    pollOnce();
  });

  const wireAdd = (idx: number, inpId: string, btnId: string) => {
    const submit = async () => {
      const name = $(inpId).value.trim();
      if (!name) return;
      const sym = (await resolveSymbolFromElf(name)) ?? { ...watchSymbol(name), name };
      addWatch(idx, sym);
      $(inpId).value = "";
      pollOnce();
    };
    $(btnId).addEventListener("click", submit);
    $(inpId).addEventListener("keydown", (e: KeyboardEvent) => {
      if (!e.isComposing && e.key === "Enter") { e.preventDefault(); submit(); }
    });
  };
  wireAdd(1, "watch1Input", "watch1AddBtn");
  wireAdd(2, "watch2Input", "watch2AddBtn");

  $("pollToggleBtn").addEventListener("click", () => (state.polling ? stopPolling(true) : startPolling(true)));
  $("hzSelect").addEventListener("change", () => { if (state.polling) { stopPolling(); startPolling(); } });
  $("hexToggleBtn").addEventListener("click", () => {
    state.hexDisplay = !state.hexDisplay;
    $("hexToggleBtn").textContent = state.hexDisplay ? "Hex" : "Dec";
    renderWatchTables();
    if (state.lastDebugSnapshot) renderCallStackLocals(state.lastDebugSnapshot);
  });
async function exportWatchCsv(): Promise<void> {
  if (!state.activeSession) {
    logEvent("请先进入调试会话后再导出 CSV。", "error");
    return;
  }
  const pollKeys = allPollTargets().map((t) => t.key);
  const params = new URLSearchParams();
  if (state.activeSession?.session_id) params.set("session_id", String(state.activeSession.session_id));
  if (pollKeys.length > 0) params.set("vars", pollKeys.join(","));
  const url = `/api/live/csv${params.toString() ? `?${params.toString()}` : ""}`;
  let csvText = "";
  try {
    const res = await fetch(url);
    if (!res.ok) {
      let detail = `HTTP ${res.status}`;
      try {
        const errJson = await res.json();
        detail = errJson?.error?.message || detail;
      } catch {
        const txt = await res.text().catch(() => "");
        if (txt) detail = txt.slice(0, 160);
      }
      const msg = `导出 CSV 失败: ${detail}`;
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
      return;
    }
    csvText = await res.text();
  } catch (err) {
    const msg = `导出 CSV 失败: ${err}`;
    logEvent(msg, "error");
    appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
    return;
  }
  const lines = csvText.trim() ? csvText.trim().split(/\r?\n/) : [];
  const rowCount = Math.max(0, lines.length - 1);
  const now = new Date();
  const pad2 = (n: number) => String(n).padStart(2, "0");
  const stamp = `${now.getFullYear()}${pad2(now.getMonth() + 1)}${pad2(now.getDate())}_${pad2(now.getHours())}${pad2(now.getMinutes())}${pad2(now.getSeconds())}`;
  const filename = `mcu_watch_${stamp}.csv`;
  const blob = new Blob(["\uFEFF" + csvText], { type: "text/csv;charset=utf-8" });

  if (typeof (window as any).showSaveFilePicker === "function") {
    try {
      const handle = await (window as any).showSaveFilePicker({
        suggestedName: filename,
        types: [{ description: "CSV 文件", accept: { "text/csv": [".csv"] } }],
      });
      const writable = await handle.createWritable();
      await writable.write(blob);
      await writable.close();
      logEvent(
        rowCount === 0
          ? `已导出 CSV（0 条采样，仅表头）: ${handle.name || filename}`
          : `已导出 CSV (${rowCount} 条采样): ${handle.name || filename}`,
        rowCount === 0 ? "info" : "ok",
      );
      return;
    } catch (err: any) {
      if (err?.name === "AbortError") {
        logEvent("已取消导出 CSV。", "info");
        return;
      }
    }
  }

  const objUrl = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = objUrl;
  a.download = filename;
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  a.remove();
  window.setTimeout(() => URL.revokeObjectURL(objUrl), 5000);
  logEvent(
    rowCount === 0
      ? `已导出 CSV（0 条采样，仅表头），请确认 Live Watch 已开启采样。`
      : `已导出 CSV (${rowCount} 条采样): ${filename}`,
    rowCount === 0 ? "info" : "ok",
  );
}

  $("exportCsvBtn").addEventListener("click", () => { void exportWatchCsv(); });

  $("symSearch").addEventListener("input", () => {
    if (state.symDebounce) clearTimeout(state.symDebounce);
    state.symDebounce = window.setTimeout(loadSymbols, 150);
  });
  $("symRamOnly").addEventListener("change", loadSymbols);
  $("sym32Only").addEventListener("change", loadSymbols);

  $("dbgHaltBtn").addEventListener("click", () => runDebugAction("halt"));
  $("dbgResetBtn")?.addEventListener("click", () => debugReset(true));
  $("dbgToolbarResetBtn")?.addEventListener("click", () => debugReset(true));
  $("dbgStopBtn")?.addEventListener("click", () => $("debugToggleBtn")?.click());
  $("dbgContinueBtn").addEventListener("click", () => runDebugAction("continue"));
  $("dbgStepOverBtn")?.addEventListener("click", () => runDebugAction("step_over"));
  $("dbgStepInBtn")?.addEventListener("click", () => runDebugAction("step_in"));
  $("dbgStepOutBtn")?.addEventListener("click", () => runDebugAction("step_out"));
  $("dbgRunToCursorBtn")?.addEventListener("click", () => runToCursorLine());
  $("dbgStepBtn").addEventListener("click", () => runDebugAction("step"));

  $("bpAddBtn").addEventListener("click", async () => {
    if (!state.activeSession) return;
    const raw = $("bpAddrInput").value.trim();
    if (!raw) return;
    // Support either hex/decimal address OR file:line syntax
    const flMatch = /^(.+):(\d+)$/.exec(raw);
    const body = flMatch && !raw.toLowerCase().startsWith("0x")
      ? { action: "set", file: flMatch[1].trim(), line: Number.parseInt(flMatch[2], 10) }
      : { action: "set", address: Number.parseInt(raw, raw.toLowerCase().startsWith("0x") ? 16 : 10) };
    if ("address" in body && (!Number.isFinite(body.address) || (body.address as number) <= 0)) return;
    const { json } = await api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({ ...body, session_id: state.activeSession?.session_id }),
    });
    if (json.ok) {
      $("bpAddrInput").value = "";
      renderDebugSnapshot(json.data);
    } else {
      logEvent(`Set BP failed: ${json.error?.message || "error"}`, "error");
    }
  });

  $("bpSyncBtn")?.addEventListener("click", () => syncSourceBreakpointsToTarget());

  $("disasmRefreshBtn")?.addEventListener("click", () => refreshDisassembly());
  $("disasmPcBtn")?.addEventListener("click", () => {
    if ($("disasmAddrInput")) $("disasmAddrInput").value = "";
    refreshDisassembly(state.lastDebugSnapshot?.pc ?? null);
  });
  $("disasmStepInstBtn")?.addEventListener("click", () => runDebugAction("step"));
  $("disasmAddrInput")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") { e.preventDefault(); refreshDisassembly(); }
  });

  $("memReadBtn")?.addEventListener("click", () => refreshMemoryDump());
  $("memSpBtn")?.addEventListener("click", () => {
    const sp = state.lastDebugSnapshot?.sp;
    if (sp != null && $("memAddrInput")) {
      memAddrUserEdited = true;
      $("memAddrInput").value = `0x${sp.toString(16).padStart(8, "0")}`;
      refreshMemoryDump(sp);
    }
  });
  $("memLenSelect")?.addEventListener("change", () => refreshMemoryDump());
  $("memWidthSelect")?.addEventListener("change", () => refreshMemoryDump());
  $("memAddrInput")?.addEventListener("input", () => { memAddrUserEdited = true; });
  $("memAddrInput")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") { e.preventDefault(); memAddrUserEdited = true; refreshMemoryDump(); }
  });

  // Wire Call Stack + Locals toolbar button & initial Periodic Window Update state
  $("callStackToolbarBtn")?.addEventListener("click", () => {
    if (state.activeSession) activateTab("rtab-callstack");
  });
  const periodicBtn = $("menuPeriodicUpdateBtn");
  if (periodicBtn) {
    periodicBtn.textContent = state.periodicWindowUpdate ? "✓ Periodic Window Update" : "Periodic Window Update";
  }

  // Wire Call Stack + Locals context menu actions (frame + local modes)
  const cslMenu = $("cslContextMenu");
  if (cslMenu) {
    cslMenu.querySelectorAll("[data-csl-cmd]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const cmd = (btn as HTMLElement).dataset.cslCmd;
        const lv = cslCtxLocal;
        const fIdx = cslCtxFrameIdx;
        const snap = cslCtxSnap;
        try { (cslMenu as any).hidePopover(); } catch { /* ignore */ }
        if (cmd === "hex") {
          $("hexToggleBtn")?.click();
        } else if (cmd === "showCaller" && snap && fIdx !== null && fIdx + 1 < (snap.call_stack || []).length) {
          const caller = snap.call_stack[fIdx + 1];
          state.selectedFrameIndex = fIdx + 1;
          renderCallStackLocals(snap);
          await syncHaltedPcHighlight(caller);
          if (isPanelVisible("btab-disasm")) await refreshDisassembly(caller.pc);
        } else if (cmd === "showCallee" && snap && fIdx !== null && (snap.call_stack || [])[fIdx]) {
          const callee = snap.call_stack[fIdx];
          state.selectedFrameIndex = fIdx;
          renderCallStackLocals(snap);
          await syncHaltedPcHighlight(callee);
          if (isPanelVisible("btab-disasm")) await refreshDisassembly(callee.pc);
        } else if (!lv) {
          return;
        } else if (cmd === "watch1" || cmd === "watch2") {
          const ch = cmd === "watch2" ? 2 : 1;
          addWatch(ch, {
            name: lv.name,
            address: lv.address ?? null,
            scalar_type: lv.type_name || "?",
          });
          logEvent(`Added local '${lv.name}' to Watch ${ch}`, "ok");
          pollOnce();
        } else if (cmd === "memory" && lv.address != null) {
          if ($("memAddrInput")) $("memAddrInput").value = `0x${lv.address.toString(16).padStart(8, "0")}`;
          document.body.dataset.panelOpen = "true";
          activateTab("btab-memory");
          await refreshMemoryDump(lv.address);
        } else if (cmd === "copy") {
          const val = formatLocalDisplayValue(lv);
          try { await navigator.clipboard.writeText(val); } catch { /* ignore */ }
        }
      });
    });
  }
}
