import { api, state } from "./state";

export interface WorkspaceEntry {
  openFiles: string[];
  activeFile: string | null;
  activeTarget: string | null;
  watch1: string[];
  watch2: string[];
  whitelistPath?: string | null;
  chip?: string | null;
  iocBindings?: Record<string, string>;
  scopeUdpRemote?: string | null;
  scopeUdpBind?: string | null;
}

export interface GlobalWorkspaceState {
  lastProject: string | null;
  recentProjects: string[];
  workspaces: Record<string, WorkspaceEntry>;
}

const MAX_RECENT_PROJECTS = 10;
const SAVE_DEBOUNCE_MS = 300;

let cachedState: GlobalWorkspaceState = {
  lastProject: null,
  recentProjects: [],
  workspaces: {},
};
let isRestoring = false;
let saveTimer: number | null = null;

export function normalizeProjectKey(p: string): string {
  return p.trim().replace(/\\/g, "/");
}

export async function loadWorkspaceMemory(): Promise<GlobalWorkspaceState> {
  try {
    const { json } = await api<GlobalWorkspaceState>("/api/workspace/state");
    if (json.ok && json.data) {
      cachedState = {
        lastProject: json.data.lastProject || null,
        recentProjects: Array.isArray(json.data.recentProjects) ? json.data.recentProjects : [],
        workspaces: json.data.workspaces && typeof json.data.workspaces === "object" ? json.data.workspaces : {},
      };
    }
  } catch {
    // Keep default empty state when backend is unavailable
  }
  return cachedState;
}

export function getSavedWorkspace(projectPath: string): WorkspaceEntry | null {
  const key = normalizeProjectKey(projectPath);
  return cachedState.workspaces[key] || null;
}

export function getSavedIocBinding(projectPath: string, targetName?: string | null): string | null {
  const entry = getSavedWorkspace(projectPath);
  if (!entry?.iocBindings) return null;
  const key = (targetName || "__default__").trim();
  return entry.iocBindings[key] || entry.iocBindings.__default__ || null;
}

export function setSavedIocBinding(projectPath: string, targetName: string | null | undefined, iocPath: string): void {
  const pkey = normalizeProjectKey(projectPath);
  if (!pkey) return;
  const tkey = (targetName || "__default__").trim();
  const prev = cachedState.workspaces[pkey] || {
    openFiles: [],
    activeFile: null,
    activeTarget: targetName || null,
    watch1: [],
    watch2: [],
  };
  const nextBindings = { ...(prev.iocBindings || {}) };
  if (iocPath.trim()) nextBindings[tkey] = iocPath.trim();
  else delete nextBindings[tkey];
  cachedState = {
    ...cachedState,
    workspaces: {
      ...cachedState.workspaces,
      [pkey]: {
        ...prev,
        iocBindings: nextBindings,
      },
    },
  };
  scheduleSaveWorkspaceMemory();
}

function buildSnapshot(): GlobalWorkspaceState | null {
  const projPath = state.project?.project_path;
  if (!projPath) return null;
  const key = normalizeProjectKey(projPath);
  const recent = [key, ...cachedState.recentProjects.filter((p) => normalizeProjectKey(p) !== key)].slice(
    0,
    MAX_RECENT_PROJECTS,
  );
  const udpRemoteEl = document.getElementById("scopeUdpRemote") as HTMLInputElement | null;
  const udpBindEl = document.getElementById("scopeUdpBind") as HTMLInputElement | null;
  const rawChip = state.runConfig.chip?.trim() || "";
  const targetDevice = state.activeTarget?.device?.trim() || "";
  const existing = cachedState.workspaces[key];
  const entry: WorkspaceEntry = {
    openFiles: state.openTabs.filter((t) => t.kind !== "scope").map((t) => t.path),
    activeFile: state.activeTabPath && state.activeTabPath !== "__studio_scope__" ? state.activeTabPath : null,
    activeTarget: state.activeTarget?.name || null,
    watch1: state.watch1.map((w) => w.path || w.name),
    watch2: state.watch2.map((w) => w.path || w.name),
    whitelistPath: state.runConfig.whitelist_path?.trim() || null,
    chip: rawChip && rawChip !== targetDevice ? rawChip : null,
    iocBindings: existing?.iocBindings ? { ...existing.iocBindings } : undefined,
    scopeUdpRemote: udpRemoteEl?.value.trim() || null,
    scopeUdpBind: udpBindEl?.value.trim() || null,
  };
  cachedState = {
    lastProject: key,
    recentProjects: recent,
    workspaces: {
      ...cachedState.workspaces,
      [key]: entry,
    },
  };
  return cachedState;
}

async function flushSave(): Promise<void> {
  const snapshot = buildSnapshot();
  if (!snapshot) return;
  try {
    await api("/api/workspace/state", {
      method: "POST",
      body: JSON.stringify(snapshot),
    });
  } catch {
    // Best-effort persistence
  }
}

export function scheduleSaveWorkspaceMemory(): void {
  if (isRestoring || !state.project?.project_path) return;
  if (saveTimer !== null) {
    window.clearTimeout(saveTimer);
  }
  saveTimer = window.setTimeout(() => {
    saveTimer = null;
    void flushSave();
  }, SAVE_DEBOUNCE_MS);
}

export async function saveWorkspaceMemoryNow(): Promise<void> {
  if (saveTimer !== null) {
    window.clearTimeout(saveTimer);
    saveTimer = null;
  }
  await flushSave();
}

export async function restoreWorkspaceEntry(
  entry: WorkspaceEntry | null,
  deps: {
    openFile: (p: string) => Promise<void>;
    addWatch: (idx: number, sym: any) => void;
    renderWatchTables: () => void;
    setActiveTab: (p: string) => void;
  },
): Promise<void> {
  const remoteEl = document.getElementById("scopeUdpRemote") as HTMLInputElement | null;
  const bindEl = document.getElementById("scopeUdpBind") as HTMLInputElement | null;
  if (remoteEl) remoteEl.value = entry?.scopeUdpRemote ?? "";
  if (bindEl) bindEl.value = entry?.scopeUdpBind || "0.0.0.0:0";
  if (!entry) return;
  isRestoring = true;
  try {
    for (const expr of entry.watch1 || []) {
      if (expr) deps.addWatch(1, { name: expr });
    }
    for (const expr of entry.watch2 || []) {
      if (expr) deps.addWatch(2, { name: expr });
    }
    deps.renderWatchTables();

    for (const f of entry.openFiles || []) {
      if (!f) continue;
      try {
        await deps.openFile(f);
      } catch {
        // Ignore missing/deleted files during restore
      }
    }
    if (entry.activeFile && state.openTabs.some((t) => t.path === entry.activeFile)) {
      deps.setActiveTab(entry.activeFile);
    }
  } finally {
    isRestoring = false;
  }
}
