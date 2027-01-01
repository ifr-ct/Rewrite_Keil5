import { $, api, logEvent, normalizePathKey, state } from "../core/state";
import { showDiagBanner } from "../core/shell";
import type { OpenTab } from "../core/types";
import { lspClient } from "./lsp";
import { openConflictDiffEditor, setSyncingModel } from "./monaco";
import { renderEditorTabs, saveTab, syncEditorView } from "./tabs";
import { inspectProject } from "../project/project";

const savingPaths = new Set<string>();
let checkingExternal = false;
let trackedProjectConfig: {
  path: string;
  mtimeMs: number | null;
  notifiedMtimeMs: number | null;
} | null = null;

interface StatEntry {
  path: string;
  exists: boolean;
  mtime_ms: number | null;
  denied?: boolean;
}

export function markTabSaving(path: string): void {
  savingPaths.add(normalizePathKey(path));
}

export function unmarkTabSaving(path: string): void {
  savingPaths.delete(normalizePathKey(path));
}

export function resetProjectConfigTracking(): void {
  trackedProjectConfig = null;
}

export function markProjectConfigSaved(): void {
  trackedProjectConfig = null;
  const banner = document.getElementById("editorDiagBanner");
  if (banner && banner.dataset.kind === "external-project-config") {
    banner.hidden = true;
    delete banner.dataset.kind;
  }
}

export async function reloadTabFromDisk(
  tab: OpenTab,
  preloaded?: { content: string; eol: "\r\n" | "\n"; mtimeMs: number | null },
): Promise<boolean> {
  let content = "";
  let eol: "\r\n" | "\n" = "\n";
  let mtimeMs: number | null = null;

  if (preloaded) {
    content = preloaded.content;
    eol = preloaded.eol;
    mtimeMs = preloaded.mtimeMs;
  } else {
    const { json } = await api(`/api/project/file?path=${encodeURIComponent(tab.path)}`);
    if (!json.ok) {
      logEvent(`Reload failed for ${tab.name}: ${json.error?.message || "error"}`, "error");
      return false;
    }
    const raw = json.data?.content || "";
    eol = raw.includes("\r\n") ? "\r\n" : "\n";
    content = raw.replace(/\r\n/g, "\n");
    mtimeMs = json.data?.mtime_ms ?? null;
  }

  tab.eol = eol;
  tab.content = content;
  tab.originalContent = content;
  tab.mtimeMs = mtimeMs;
  tab.dirty = false;
  tab.externalConflict = null;
  tab.externalDeleted = false;
  tab.diffMode = false;

  if (tab.model) {
    setSyncingModel(true);
    tab.model.setValue(content);
    setSyncingModel(false);
    lspClient.didChange(tab);
  }

  renderEditorTabs();
  if (state.activeTabPath === tab.path) {
    syncEditorView(null);
  }
  return true;
}

export async function enterExternalConflict(tab: OpenTab, openDiff: boolean): Promise<void> {
  const { json } = await api(`/api/project/file?path=${encodeURIComponent(tab.path)}`);
  if (!json.ok) {
    logEvent(`Cannot read disk version of ${tab.name}: ${json.error?.message || "error"}`, "error");
    return;
  }
  const raw = json.data?.content || "";
  const diskEol: "\r\n" | "\n" = raw.includes("\r\n") ? "\r\n" : "\n";
  const diskContent = raw.replace(/\r\n/g, "\n");
  tab.externalConflict = {
    diskContent,
    diskEol,
    diskMtimeMs: json.data?.mtime_ms ?? null,
  };
  tab.externalDeleted = false;
  tab.diffMode = openDiff;
  renderEditorTabs();
  if (state.activeTabPath === tab.path) {
    syncEditorView(null);
  }
}

export function syncConflictBannerForActiveTab(): void {
  const banner = document.getElementById("editorDiagBanner");
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (tab?.externalConflict) {
    const conflict = tab.externalConflict;
    showDiagBanner(
      `${tab.name} 在外部被修改，当前有未保存更改`,
      true,
      tab.diffMode ? "退出对比" : "对比差异",
      () => {
        tab.diffMode = !tab.diffMode;
        renderEditorTabs();
        syncEditorView(null);
      },
      [
        {
          label: "采用磁盘版本",
          onClick: () => {
            void reloadTabFromDisk(tab, {
              content: conflict.diskContent,
              eol: conflict.diskEol,
              mtimeMs: conflict.diskMtimeMs,
            });
          },
        },
        {
          label: "覆盖保存到磁盘",
          primary: true,
          onClick: () => {
            void saveTab(tab, true).then((ok) => {
              if (ok) {
                renderEditorTabs();
                syncEditorView(null);
              }
            });
          },
        },
      ],
    );
    if (banner) banner.dataset.kind = "external-conflict";
    return;
  }

  if (tab?.externalDeleted) {
    showDiagBanner(
      `${tab.name} 已在外部被删除（内存内容仍保留）`,
      true,
      "重新写入磁盘",
      () => {
        void saveTab(tab, true).then((ok) => {
          if (ok) {
            renderEditorTabs();
            syncEditorView(null);
          }
        });
      },
    );
    if (banner) banner.dataset.kind = "external-conflict";
    return;
  }

  if (banner && banner.dataset.kind === "external-conflict") {
    banner.hidden = true;
    delete banner.dataset.kind;
  }
}

export async function checkExternalChanges(): Promise<void> {
  if (checkingExternal) return;
  const tabCandidates = state.openTabs.filter(
    (t) => t.kind !== "scope" && !savingPaths.has(normalizePathKey(t.path)),
  );
  const projectPath = state.project?.project_path?.trim() || "";
  if (!tabCandidates.length && !projectPath) return;

  const paths: string[] = tabCandidates.map((t) => t.path);
  const projectKey = projectPath ? normalizePathKey(projectPath) : "";
  if (projectPath && !paths.some((p) => normalizePathKey(p) === projectKey)) {
    paths.push(projectPath);
  }

  checkingExternal = true;
  try {
    const { json } = await api("/api/project/files/stat", {
      method: "POST",
      body: JSON.stringify({ paths }),
    });
    if (!json.ok || !Array.isArray(json.data?.entries)) return;

    const entryMap = new Map<string, StatEntry>();
    for (const entry of json.data.entries as StatEntry[]) {
      entryMap.set(normalizePathKey(entry.path), entry);
    }

    // Track project configuration file external modification.
    if (projectPath && !savingPaths.has(projectKey)) {
      const pEntry = entryMap.get(projectKey);
      if (pEntry && !pEntry.denied && pEntry.exists && pEntry.mtime_ms != null) {
        if (!trackedProjectConfig || normalizePathKey(trackedProjectConfig.path) !== projectKey) {
          trackedProjectConfig = {
            path: projectPath,
            mtimeMs: pEntry.mtime_ms,
            notifiedMtimeMs: null,
          };
        } else if (
          trackedProjectConfig.mtimeMs != null
          && pEntry.mtime_ms !== trackedProjectConfig.mtimeMs
          && trackedProjectConfig.notifiedMtimeMs !== pEntry.mtime_ms
        ) {
          trackedProjectConfig.notifiedMtimeMs = pEntry.mtime_ms;
          const projName = projectPath.split(/[\\/]/).pop() || projectPath;
          logEvent(`工程配置已在外部修改: ${projName}`, "info");
          showDiagBanner(
            `工程配置 ${projName} 已在外部修改`,
            true,
            "重新加载工程",
            () => {
              markProjectConfigSaved();
              void inspectProject(projectPath, state.activeTarget?.name);
            },
          );
          const banner = document.getElementById("editorDiagBanner");
          if (banner) banner.dataset.kind = "external-project-config";
        }
      }
    }

    let tabsChanged = false;
    let activeBannerNeedsSync = false;

    for (const tab of tabCandidates) {
      const tabKey = normalizePathKey(tab.path);
      if (savingPaths.has(tabKey)) continue;
      const entry = entryMap.get(tabKey);
      if (!entry || entry.denied) continue;

      if (!entry.exists) {
        if (!tab.externalDeleted) {
          tab.externalDeleted = true;
          tab.dirty = true;
          tabsChanged = true;
          if (state.activeTabPath === tab.path) activeBannerNeedsSync = true;
          logEvent(`文件已在外部被删除（保留内存内容）: ${tab.name}`, "error");
        }
        continue;
      }

      if (tab.externalDeleted) {
        tab.externalDeleted = false;
        tabsChanged = true;
        if (state.activeTabPath === tab.path) activeBannerNeedsSync = true;
      }

      if (
        entry.mtime_ms == null
        || tab.mtimeMs == null
        || entry.mtime_ms === tab.mtimeMs
        || tab.externalConflict?.diskMtimeMs === entry.mtime_ms
      ) {
        continue;
      }

      const { json: fileJson } = await api(`/api/project/file?path=${encodeURIComponent(tab.path)}`);
      if (!fileJson.ok) continue;

      const raw = fileJson.data?.content || "";
      const diskEol: "\r\n" | "\n" = raw.includes("\r\n") ? "\r\n" : "\n";
      const normalized = raw.replace(/\r\n/g, "\n");
      const diskMtimeMs = fileJson.data?.mtime_ms ?? entry.mtime_ms;

      if (normalized === tab.content) {
        tab.mtimeMs = diskMtimeMs;
        tab.originalContent = normalized;
        tab.dirty = false;
        tab.externalConflict = null;
        tab.diffMode = false;
        tabsChanged = true;
        if (state.activeTabPath === tab.path) activeBannerNeedsSync = true;
        continue;
      }

      if (!tab.dirty) {
        const reloaded = await reloadTabFromDisk(tab, {
          content: normalized,
          eol: diskEol,
          mtimeMs: diskMtimeMs,
        });
        if (reloaded) {
          logEvent(`外部已更新并自动重载: ${tab.name}`, "info");
          if (state.activeTabPath === tab.path) {
            $("editorDirtyHint").textContent = "已从磁盘自动重载";
          }
        }
        continue;
      }

      const hadConflict = Boolean(tab.externalConflict);
      tab.externalConflict = {
        diskContent: normalized,
        diskEol,
        diskMtimeMs,
      };
      tabsChanged = true;
      if (!hadConflict) {
        logEvent(`检测到外部修改冲突: ${tab.name}`, "error");
      }
      if (state.activeTabPath === tab.path) {
        if (tab.diffMode) {
          openConflictDiffEditor(tab);
        }
        activeBannerNeedsSync = true;
      }
    }

    if (tabsChanged) renderEditorTabs();
    if (activeBannerNeedsSync) syncConflictBannerForActiveTab();
  } finally {
    checkingExternal = false;
  }
}
