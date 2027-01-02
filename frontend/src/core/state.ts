import type { ApiResult, DebugStartMode, StudioRunConfig, StudioState } from "./types";

const DEFAULT_RUN_CONFIG: StudioRunConfig = {
  probe_serial: "",
  chip: "",
  elf_path: "",
  whitelist_path: "",
  debug_mode: "live",
  reset_on_connect: true,
  flash_backend: "probe_rs",
  flash_clock_khz: 5000,
  flash_erase_mode: "erase_sectors",
  flash_preverify: false,
  flash_verify: true,
  flash_reset_and_run: true,
  flash_flm: "",
  flash_dbgconf: "",
  flash_dbgconf_stop: false,
};

function loadSavedRunConfig(): StudioRunConfig {
  try {
    const raw = localStorage.getItem("mcu-ide-run-config");
    if (!raw) return { ...DEFAULT_RUN_CONFIG };
    const parsed = JSON.parse(raw);
    const mode: DebugStartMode = parsed?.debug_mode === "halt" ? "halt" : "live";
    return {
      ...DEFAULT_RUN_CONFIG,
      ...parsed,
      whitelist_path: "",
      debug_mode: mode,
      reset_on_connect: parsed?.reset_on_connect !== false,
      flash_backend: parsed?.flash_backend === "uv4" ? "uv4" : "probe_rs",
      flash_clock_khz: Number(parsed?.flash_clock_khz) || 5000,
    };
  } catch {
    return { ...DEFAULT_RUN_CONFIG };
  }
}

export function saveRunConfig(): void {
  try {
    state.runConfig.debug_mode = state.debugStartMode;
    localStorage.setItem(
      "mcu-ide-run-config",
      JSON.stringify({ ...state.runConfig, whitelist_path: "" }),
    );
  } catch { /* ignore quota errors */ }
}

const initialRunConfig = loadSavedRunConfig();

export const PALETTE = [
  "#4f9cff",
  "#4ec9b0",
  "#dcdcaa",
  "#f48771",
  "#c586c0",
  "#38bdf8",
  "#fb923c",
  "#a3e635",
];

function loadSavedBreakpoints(): Map<string, Set<number>> {
  try {
    const raw = localStorage.getItem("mcu-ide-breakpoints");
    if (!raw) return new Map();
    const obj = JSON.parse(raw);
    const map = new Map<string, Set<number>>();
    for (const [k, arr] of Object.entries(obj || {})) {
      if (Array.isArray(arr) && arr.length) {
        map.set(k, new Set(arr.filter((n): n is number => Number.isInteger(n) && n > 0)));
      }
    }
    return map;
  } catch {
    return new Map();
  }
}

export function saveBreakpointsToStorage(): void {
  try {
    const obj: Record<string, number[]> = {};
    for (const [k, set] of state.sourceBreakpoints.entries()) {
      if (set.size) obj[k] = Array.from(set).sort((a, b) => a - b);
    }
    localStorage.setItem("mcu-ide-breakpoints", JSON.stringify(obj));
  } catch { /* ignore quota errors */ }
}

function loadSavedBreakpointConfigs(): import("./types").SavedBreakpointConfig[] {
  try {
    const raw = localStorage.getItem("mcu-ide-breakpoint-configs");
    if (!raw) return [];
    const arr = JSON.parse(raw);
    return Array.isArray(arr) ? arr : [];
  } catch {
    return [];
  }
}

export function saveBreakpointConfigsToStorage(): void {
  try {
    localStorage.setItem("mcu-ide-breakpoint-configs", JSON.stringify(state.breakpointConfigs || []));
  } catch { /* ignore quota errors */ }
}

export const state: StudioState = {
  project: null,
  activeTarget: null,
  targetOptions: null,
  elfPath: "",
  compiledBuildId: null,
  compiledElfPath: "",
  activeSession: null,
  whitelist: { rules: [] },
  openTabs: [],
  activeTabPath: null,
  watch1: [],
  watch2: [],
  symbolsCache: [],
  hexDisplay: false,
  samples: [],
  polling: false,
  pollTimer: null,
  batches: 0,
  busReads: 0,
  receipts: [],
  pendingTune: null,
  symDebounce: null,
  diagErrors: 0,
  diagWarnings: 0,
  trustedProjects: new Set(),
  buildJobTimer: null,
  buildTickTimer: null,
  buildStartMs: 0,
  isBuilding: false,
  lastBuildLog: "",
  svdPath: "",
  svdRegisters: [],
  svdValues: {},
  paletteItems: [],
  paletteIndex: 0,
  navBack: [],
  navForward: [],
  langIndexed: false,
  findHistory: [],
  lastFindMatches: [],
  lastFindCursor: -1,
  lastDiagnostics: [],
  sourceBreakpoints: loadSavedBreakpoints(),
  breakpointConfigs: loadSavedBreakpointConfigs(),
  haltedPcLocation: null,
  lastDebugSnapshot: null,
  selectedFrameIndex: 0,
  expandedFrames: new Set([0]),
  editingWatch: null,
  periodicWindowUpdate: (() => {
    try { return localStorage.getItem("mcu-ide-periodic-update") === "true"; } catch { return false; }
  })(),
  periodicDebugTimer: null,
  prevRegisters: null,
  prevMemoryDump: null,
  boundBreakpoints: [],
  debugStartMode: initialRunConfig.debug_mode,
  runConfig: initialRunConfig,
  availableProbes: [],
};

function parseHexOpt(s: string | undefined): number | undefined {
  if (!s) return undefined;
  const t = s.trim();
  if (!t) return undefined;
  const n = Number.parseInt(t, t.toLowerCase().startsWith("0x") ? 16 : 10);
  return Number.isFinite(n) && n >= 0 ? n : undefined;
}

export function resolveEffectiveRunConfig(): StudioRunConfig & {
  ram_start?: number;
  ram_size?: number;
  protocol?: string;
} {
  const ds = state.targetOptions?.debug?.driver_setup;
  const f = ds?.flash;
  const p = ds?.pack;
  const d = ds?.debug;
  const cfg = state.runConfig;
  const firstHardware = state.availableProbes.find((x) => x.serial && !x.serial.startsWith("sim"));
  const fallbackProbe = firstHardware?.serial || state.availableProbes[0]?.serial || "sim-ide";
  const flm = cfg.flash_flm?.trim() || f?.algorithms?.[0]?.path || "";
  const dbgconf = cfg.flash_dbgconf?.trim() || (p?.enable_dbgconf && p?.dbgconf_path ? p.dbgconf_path : "");
  return {
    probe_serial: cfg.probe_serial?.trim() || fallbackProbe,
    chip: cfg.chip?.trim() || state.activeTarget?.device || "STM32H723VETx",
    elf_path: cfg.elf_path?.trim() || state.elfPath || state.activeTarget?.artifact_candidates?.[0] || "",
    whitelist_path: cfg.whitelist_path?.trim() || "",
    debug_mode: state.debugStartMode || cfg.debug_mode || "live",
    reset_on_connect: cfg.reset_on_connect !== false,
    flash_backend: cfg.flash_backend === "uv4" ? "uv4" : "probe_rs",
    flash_clock_khz: Number(cfg.flash_clock_khz) || Number(d?.max_clock_khz) || 5000,
    flash_erase_mode: cfg.flash_erase_mode || f?.erase_mode || "erase_sectors",
    flash_preverify: Boolean(cfg.flash_preverify),
    flash_verify: cfg.flash_verify !== false,
    flash_reset_and_run: cfg.flash_reset_and_run !== false,
    flash_flm: flm,
    flash_dbgconf: dbgconf,
    flash_dbgconf_stop: Boolean(cfg.flash_dbgconf_stop || p?.stop_on_error),
    ram_start: parseHexOpt(f?.ram_start),
    ram_size: parseHexOpt(f?.ram_size),
    protocol: d?.port || undefined,
  };
}

export const $ = (id: string): any => document.getElementById(id);

export function el(
  tag: string,
  props: Record<string, any> = {},
  children: Array<Node | string | null | undefined> = [],
): HTMLElement {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === "text") node.textContent = v;
    else if (k === "class") node.className = v;
    else if (k.startsWith("on") && typeof v === "function") node.addEventListener(k.slice(2), v);
    else if (v !== undefined && v !== null) node.setAttribute(k, String(v));
  }
  for (const c of children) {
    if (typeof c === "string") node.appendChild(document.createTextNode(c));
    else if (c) node.appendChild(c);
  }
  return node;
}

export function tsNow(): string {
  return new Date().toLocaleTimeString();
}

export function logEvent(msg: string, level: "info" | "error" | "ok" = "info"): void {
  const box = $("eventLog");
  if (!box) return;
  const cls = level === "error" ? "sev-error" : level === "ok" ? "sev-ok" : "";
  box.appendChild(el("div", { class: cls, text: `[${tsNow()}] ${msg}` }));
  box.scrollTop = box.scrollHeight;
}

export function setBottomPanelOpen(open: boolean): void {
  document.body.dataset.panelOpen = open ? "true" : "false";
  const btn = $("statusPanelBtn");
  if (btn) btn.setAttribute("aria-pressed", open ? "true" : "false");
}

export function activateTab(id: string): void {
  const btn = $(id);
  if (btn) btn.click();
}

export function openOutputPanel(): void {
  setBottomPanelOpen(true);
  activateTab("btab-output");
}

export function appendOutputLine(text: string): void {
  const box = $("rawBuildLog");
  if (!box) return;
  box.textContent += (box.textContent && !box.textContent.endsWith("\n") ? "\n" : "") + text + "\n";
  box.scrollTop = box.scrollHeight;
}

export function setOutputText(text: string): void {
  const box = $("rawBuildLog");
  if (!box) return;
  box.textContent = text;
  box.scrollTop = box.scrollHeight;
}

export const STUDIO_TOKEN =
  (document.querySelector('meta[name="mcu-studio-token"]') as HTMLMetaElement | null)?.content || "";

export async function api<T = any>(url: string, opts: RequestInit = {}): Promise<ApiResult<T>> {
  const headers: Record<string, string> = {};
  if (opts.body) headers["Content-Type"] = "application/json";
  if (STUDIO_TOKEN) headers["X-Studio-Token"] = STUDIO_TOKEN;
  const res = await fetch(url, {
    ...opts,
    headers: { ...headers, ...((opts.headers as Record<string, string>) || {}) },
  });
  const text = await res.text();
  let json: any;
  try {
    json = JSON.parse(text);
  } catch {
    json = { ok: false, error: { message: text } };
  }
  return { status: res.status, json };
}

export function displayPath(p: string | null | undefined): string {
  return (p || "").replace(/^(?:\\\\\?\\|\/\/\?\/)/, "");
}

export function normalizePathKey(p: string | null | undefined): string {
  const cleaned = displayPath(p).replace(/\//g, "\\");
  const parts = cleaned.split("\\");
  const resolved: string[] = [];
  for (let i = 0; i < parts.length; i++) {
    const seg = parts[i];
    if (!seg || seg === ".") {
      if (i === 0 && /^[a-zA-Z]:$/.test(seg)) resolved.push(seg);
      continue;
    }
    if (seg === "..") {
      if (resolved.length > 1 || (resolved.length === 1 && !/^[a-zA-Z]:$/.test(resolved[0]))) {
        resolved.pop();
      }
      continue;
    }
    resolved.push(seg);
  }
  return resolved.join("\\").toLowerCase();
}

export function updateNavButtons(): void {
  const back = $("navBackBtn");
  const fwd = $("navFwdBtn");
  if (back) back.disabled = state.navBack.length === 0;
  if (fwd) fwd.disabled = state.navForward.length === 0;
}

export function pushNavHistory(path: string, line: number): void {
  if (!path) return;
  const key = normalizePathKey(path);
  const top = state.navBack.at(-1);
  if (top && normalizePathKey(top.path) === key && top.line === line) return;
  state.navBack.push({ path: displayPath(path), line: line || 1 });
  if (state.navBack.length > 50) state.navBack.shift();
  state.navForward = [];
  updateNavButtons();
}

export function fmtBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}
