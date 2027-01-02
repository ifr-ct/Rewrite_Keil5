import { createFileIcon, createFolderIcon } from "../core/fileIcons";
import { $, api, appendOutputLine, el, fmtBytes, logEvent, normalizePathKey, openOutputPanel, resolveEffectiveRunConfig, saveRunConfig, state, tsNow } from "../core/state";
import { applyDiagnosticsToAllModels, disposeTabModel, getMonacoEditor, pathToMonacoUri } from "../editor/monaco";
import { markProjectConfigSaved, markTabSaving, unmarkTabSaving } from "../editor/externalSync";
import { openFileOptionsDialog } from "./fileOptions";
import { openEditorFile, renderEditorTabs, syncEditorView } from "../editor/tabs";
import { lspClient } from "../editor/lsp";
import {
  addWatch,
  invalidatePendingSymbolLoads,
  loadSymbols,
  refreshLiveStatus,
  renderWatchTables,
  stopDebugSessionForSwitch,
  syncFirmwareMatchUi,
  unbindWatchChannels,
} from "../debug/live";
import { cancelActiveBuild, resetBuildOutputForSwitch } from "./build";
import {
  getSavedWorkspace,
  normalizeProjectKey,
  restoreWorkspaceEntry,
  saveWorkspaceMemoryNow,
  scheduleSaveWorkspaceMemory,
} from "../core/workspaceMemory";
import { refreshProbeDropdowns } from "./driverSetup";
import { loadGitStatus } from "./git";
import { loadPacks, renderPacks } from "./packs";
import { refreshMcpInfo } from "../core/shell";
import { openTargetOptions } from "./options";
import { openCubeMxDialog } from "./cubemx";
import { rebindScopeChannelsForElf } from "../scope/scope";

export { loadGitStatus, loadPacks, renderPacks };

function isKeilProject(): boolean {
  return Boolean(state.project?.project_path?.toLowerCase?.().endsWith(".uvprojx"));
}

function applyUpdatedProject(updated: any): void {
  if (!updated) return;
  const curName = state.activeTarget?.name;
  state.project = updated;
  state.activeTarget = (updated.targets || []).find((t: any) => t.name === curName) || updated.targets?.[0] || null;
  renderProjectTree();
  indexCppProject(true);
}

let pendingTreeAction: (() => Promise<string | void>) | null = null;
const expandedGroups = new Set<string>();

function setTreeActionError(msg: string | null): void {
  const errEl = document.getElementById("treeActionError");
  if (!errEl) return;
  if (msg) {
    errEl.textContent = msg;
    errEl.hidden = false;
  } else {
    errEl.textContent = "";
    errEl.hidden = true;
  }
}

async function withUvprojxSaving<T>(fn: () => Promise<T>): Promise<T> {
  const projPath = state.project?.project_path || "";
  if (projPath) markTabSaving(projPath);
  try {
    const res = await fn();
    markProjectConfigSaved();
    return res;
  } finally {
    if (projPath) unmarkTabSaving(projPath);
  }
}

function openTreeModal(
  title: string,
  bodyNodes: Node[],
  okLabel: string,
  danger: boolean,
  onConfirm: () => Promise<string | void>,
): void {
  const dlg = $("treeActionDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  $("tree-action-title").textContent = title;
  const body = $("treeActionBody");
  body.replaceChildren(...bodyNodes);
  setTreeActionError(null);
  const okBtn = $("treeActionOkBtn") as HTMLButtonElement;
  okBtn.textContent = okLabel;
  okBtn.disabled = false;
  okBtn.className = danger ? "btn btn-danger" : "btn btn-primary";
  const cancelBtn = $("treeActionCancelBtn") as HTMLButtonElement;
  if (danger) cancelBtn.setAttribute("autofocus", "");
  else cancelBtn.removeAttribute("autofocus");
  pendingTreeAction = onConfirm;
  dlg.showModal();
  const focusEl = body.querySelector("[autofocus]") as HTMLElement | null;
  if (focusEl && !danger) window.setTimeout(() => focusEl.focus(), 0);
}

function showTreeContextMenu(
  anchorEl: HTMLElement | null,
  x: number,
  y: number,
  items: Array<{ label: string; run: () => void; danger?: boolean; sep?: boolean }>,
): void {
  const menu = $("treeContextMenu") as HTMLElement | null;
  const inner = $("treeContextMenuInner") as HTMLElement | null;
  const ctxAnchor = $("treeCtxAnchor") as HTMLElement | null;
  if (!menu || !inner) return;
  inner.replaceChildren();
  for (const it of items) {
    if (it.sep) {
      inner.appendChild(el("hr", { "aria-hidden": "true" }));
      continue;
    }
    inner.appendChild(el("button", {
      type: "button",
      text: it.label,
      style: it.danger ? "color: var(--err);" : undefined,
      onclick: () => {
        try { (menu as any).hidePopover?.(); } catch { /* ignore */ }
        it.run();
      },
    }));
  }
  const useAnchorPos = typeof CSS !== "undefined" && CSS.supports?.("anchor-name: --a");
  if (anchorEl && useAnchorPos) {
    menu.style.removeProperty("left");
    menu.style.removeProperty("top");
    try { (menu as any).showPopover?.({ source: anchorEl }); return; } catch { /* fallback */ }
  }
  if (ctxAnchor && useAnchorPos) {
    ctxAnchor.style.left = `${x}px`;
    ctxAnchor.style.top = `${y}px`;
    menu.style.removeProperty("left");
    menu.style.removeProperty("top");
    try { (menu as any).showPopover?.({ source: ctxAnchor }); return; } catch { /* fallback */ }
  }
  menu.style.left = `${Math.min(x, window.innerWidth - 200)}px`;
  menu.style.top = `${Math.min(y, window.innerHeight - 220)}px`;
  try { (menu as any).showPopover?.(); } catch { /* ignore */ }
}

export function openAddGroupDialog(): void {
  if (!isKeilProject() || !state.activeTarget) {
    logEvent("仅支持向 Keil .uvprojx 工程添加 Group。", "error");
    return;
  }
  const input = el("input", { type: "text", class: "mono", placeholder: "例如 Drivers 或 BSP", autofocus: "" }) as HTMLInputElement;
  openTreeModal("新建 Group", [el("label", {}, ["Group 名称", input])], "创建", false, async () => {
    const group_name = input.value.trim();
    if (!group_name) return "请输入 Group 名称。";
    const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/add", {
      method: "POST",
      body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, group_name }),
    }));
    if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Add group failed: ${msg}`, "error"); return msg; }
    expandedGroups.add(group_name);
    applyUpdatedProject(json.data?.project);
    logEvent(`Added group '${group_name}'`, "ok");
  });
}

export function openRenameGroupDialog(oldName: string): void {
  const input = el("input", { type: "text", class: "mono", value: oldName, autofocus: "" }) as HTMLInputElement;
  openTreeModal(`重命名 Group: ${oldName}`, [el("label", {}, ["新 Group 名称", input])], "重命名", false, async () => {
    const new_name = input.value.trim();
    if (!new_name || new_name === oldName) return;
    const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/rename", {
      method: "POST",
      body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, old_name: oldName, new_name }),
    }));
    if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Rename group failed: ${msg}`, "error"); return msg; }
    expandedGroups.delete(oldName);
    expandedGroups.add(new_name);
    applyUpdatedProject(json.data?.project);
    logEvent(`Renamed group '${oldName}' -> '${new_name}'`, "ok");
  });
}

export function openDeleteGroupDialog(groupName: string, fileCount: number): void {
  const note = el("div", {
    class: "meta-box small",
    text: fileCount > 0
      ? `确定从 .uvprojx 删除 Group "${groupName}"？其中 ${fileCount} 个文件引用将一并移除（不会删除磁盘文件）。`
      : `确定从 .uvprojx 删除空 Group "${groupName}"？`,
  });
  openTreeModal("删除 Group", [note], "确认删除", true, async () => {
    const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/delete", {
      method: "POST",
      body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, group_name: groupName }),
    }));
    if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Delete group failed: ${msg}`, "error"); return msg; }
    expandedGroups.delete(groupName);
    applyUpdatedProject(json.data?.project);
    logEvent(`Deleted group '${groupName}'`, "ok");
  });
}

function getAllGroupNames(): string[] {
  const t = state.activeTarget;
  if (!t) return [];
  const names = new Set<string>(t.groups || []);
  for (const f of t.files || []) if (f.group) names.add(f.group);
  return Array.from(names);
}

function inferGroupDefaultDir(groupName: string): string {
  const files = (state.activeTarget?.files || []).filter((f: any) => f.group === groupName && f.path);
  for (const f of files) {
    const p = String(f.path).replace(/\//g, "\\");
    const idx = p.lastIndexOf("\\");
    if (idx > 0) return p.slice(0, idx);
  }
  return ".";
}

function combineNewFilePath(dirRaw: string, nameRaw: string, extRaw: string, useExt: boolean): string {
  const name = nameRaw.trim().replace(/\//g, "\\");
  if (!name) return "";
  const isAbs = /^[a-zA-Z]:\\/.test(name) || name.startsWith("\\\\");
  if (isAbs) return name;

  const baseIdx = name.lastIndexOf("\\");
  const filePart = baseIdx >= 0 ? name.slice(baseIdx + 1) : name;
  const hasExplicitExt = filePart.includes(".") && !filePart.startsWith(".");
  let finalName = name;
  if (useExt && !hasExplicitExt) {
    let ext = extRaw.trim();
    if (ext && !ext.startsWith(".")) ext = `.${ext}`;
    finalName = `${name}${ext}`;
  }

  const dir = dirRaw.trim().replace(/\//g, "\\").replace(/[\\]+$/, "");
  if (baseIdx >= 0 || !dir || dir === ".") return finalName;
  return `${dir}\\${finalName}`;
}

export function openNewFileDialog(): void {
  if (!state.project?.base_dir) {
    logEvent("请先打开一个工程。", "error");
    return;
  }
  openAddFileDialog(undefined, true, true);
}

export function openAddFileDialog(defaultGroup?: string, createOnDisk = true, allowStandalone = false): void {
  const keil = isKeilProject() && Boolean(state.activeTarget);
  if (!keil && !allowStandalone) {
    logEvent("仅支持向 Keil .uvprojx 工程添加文件。", "error");
    return;
  }
  const groups = keil ? getAllGroupNames() : [];
  if (keil && !groups.length && !allowStandalone) {
    logEvent("工程暂无 Group，请先新建一个 Group。", "error");
    openAddGroupDialog();
    return;
  }

  const gSel = el("select", {}) as HTMLSelectElement;
  if (keil) {
    for (const g of groups) {
      const opt = el("option", { value: g, text: g }) as HTMLOptionElement;
      if (defaultGroup === g) opt.selected = true;
      gSel.appendChild(opt);
    }
    if (allowStandalone) {
      gSel.appendChild(el("option", { value: "", text: "仅创建磁盘文件（不加入工程树）" }));
      if (!groups.length) gSel.value = "";
    }
  }

  let dirEditedManually = false;
  const dirInput = el("input", {
    type: "text",
    class: "mono",
    value: keil && gSel.value ? inferGroupDefaultDir(gSel.value) : ".",
    placeholder: "相对于工程目录，如 ..\\App 或 .",
  }) as HTMLInputElement;
  dirInput.addEventListener("input", () => { dirEditedManually = true; updatePreview(); });

  const nameInput = el("input", {
    type: "text",
    class: "mono",
    placeholder: createOnDisk ? "例如 motor_ctrl 或 readme.txt" : "选择或输入已有文件路径",
    autofocus: "",
  }) as HTMLInputElement;
  const extInput = el("input", {
    type: "text",
    class: "mono",
    list: "newFileExtList",
    value: ".c",
    placeholder: "留空或自定义",
  }) as HTMLInputElement;
  const previewEl = el("div", { class: "small muted mono", text: "路径预览: —" });
  const createChk = el("input", { type: "checkbox" }) as HTMLInputElement;
  createChk.checked = createOnDisk;
  const extLabel = el("label", {}, ["后缀 (可自定义)", extInput]);
  extLabel.hidden = !createOnDisk;

  const updatePreview = () => {
    const useExt = createChk.checked && !extLabel.hidden;
    const combined = combineNewFilePath(dirInput.value, nameInput.value, extInput.value, useExt);
    previewEl.textContent = combined ? `路径预览: ${combined}` : "路径预览: —";
  };
  gSel.addEventListener("change", () => {
    if (!dirEditedManually) dirInput.value = gSel.value ? inferGroupDefaultDir(gSel.value) : ".";
    updatePreview();
  });
  nameInput.addEventListener("input", updatePreview);
  extInput.addEventListener("input", updatePreview);
  createChk.addEventListener("change", () => {
    extLabel.hidden = !createChk.checked;
    updatePreview();
  });

  const browseBtn = el("button", {
    type: "button",
    class: "btn btn-xs",
    text: "浏览已有文件…",
    onclick: async () => {
      const { json } = await api("/api/dialog/open", {
        method: "POST",
        body: JSON.stringify({ kind: "file", initial_dir: state.project?.base_dir || undefined }),
      });
      if (json.ok && !json.data?.cancelled && json.data?.path) {
        nameInput.value = json.data.path;
        createChk.checked = false;
        extLabel.hidden = true;
        updatePreview();
      }
    },
  });

  const nodes: Node[] = [];
  if (keil) nodes.push(el("label", {}, ["所属 Group", gSel]));
  nodes.push(
    el("label", {}, ["目标目录", dirInput]),
    el("div", { class: "new-file-name-row" }, [
      el("label", {}, ["文件名", nameInput]),
      extLabel,
    ]),
    previewEl,
    el("div", { class: "opt-row-inline" }, [
      el("label", { class: "inline-check small" }, [createChk, "若磁盘不存在则自动创建空文件"]),
      browseBtn,
    ]),
  );

  openTreeModal(
    createOnDisk ? "新建文件" : "添加已有文件到工程",
    nodes,
    createOnDisk ? "创建并打开" : "添加",
    false,
    async () => {
      const file_path = combineNewFilePath(dirInput.value, nameInput.value, extInput.value, createChk.checked && !extLabel.hidden);
      if (!file_path) return "请输入文件名。";
      const group_name = keil ? gSel.value : "";

      if (keil && group_name) {
        const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/add", {
          method: "POST",
          body: JSON.stringify({
            project_path: state.project.project_path,
            target: state.activeTarget.name,
            group_name,
            file_path,
            create_on_disk: createChk.checked,
            content: "",
          }),
        }));
        if (!json.ok) {
          const msg = json.error?.message || "添加文件失败";
          logEvent(`Add file failed: ${msg}`, "error");
          return msg;
        }
        expandedGroups.add(group_name);
        applyUpdatedProject(json.data?.project);
        logEvent(`Created file '${file_path}' in '${group_name}'`, "ok");
        if (json.data?.added_path) {
          await openEditorFile(json.data.added_path, 1, null, true);
          getMonacoEditor()?.focus();
        }
        return;
      }

      const isAbs = /^[a-zA-Z]:[\\/]/.test(file_path) || file_path.startsWith("\\\\");
      const fullPath = isAbs ? file_path : `${state.project.base_dir}\\${file_path.replace(/\//g, "\\")}`;
      const { json } = await api("/api/project/file/create", {
        method: "POST",
        body: JSON.stringify({ path: fullPath, content: "" }),
      });
      if (!json.ok) {
        const msg = json.error?.message || "创建文件失败";
        logEvent(`Create failed: ${msg}`, "error");
        return msg;
      }
      logEvent(`Created empty file '${json.data.path}'`, "ok");
      await openEditorFile(json.data.path, 1, null, true);
      getMonacoEditor()?.focus();
      indexCppProject(true);
    },
  );
}

export function openRenameFileDialog(f: any): void {
  const baseName = (f.path.split(/[\\/]/).pop() || f.path);
  const nameInput = el("input", { type: "text", class: "mono", value: baseName, autofocus: "" }) as HTMLInputElement;
  const diskChk = el("input", { type: "checkbox" }) as HTMLInputElement;
  diskChk.checked = true;
  openTreeModal(
    `重命名文件: ${baseName}`,
    [
      el("label", {}, ["新文件名", nameInput]),
      el("label", { class: "inline-check small" }, [diskChk, "同时重命名磁盘文件"]),
    ],
    "重命名",
    false,
    async () => {
      const new_name = nameInput.value.trim();
      if (!new_name || new_name === baseName) return;
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/rename", {
        method: "POST",
        body: JSON.stringify({
          project_path: state.project.project_path,
          target: state.activeTarget.name,
          group_name: f.group,
          old_file_path: f.resolved_path || f.path,
          new_name,
          rename_on_disk: diskChk.checked,
        }),
      }));
      if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Rename file failed: ${msg}`, "error"); return msg; }
      // Update any open tab pointing to the renamed file
      const oldKey = normalizePathKey(json.data?.old_path || f.resolved_path);
      const tab = state.openTabs.find((t) => normalizePathKey(t.path) === oldKey);
      if (tab && json.data?.new_path) {
        const wasActive = state.activeTabPath === tab.path;
        disposeTabModel(tab);
        tab.path = json.data.new_path;
        tab.name = new_name;
        if (window.monaco?.editor) {
          tab.model = window.monaco.editor.createModel(tab.content, undefined, pathToMonacoUri(tab.path));
        }
        if (wasActive) state.activeTabPath = tab.path;
        renderEditorTabs();
        syncEditorView(null);
      }
      applyUpdatedProject(json.data?.project);
      logEvent(`Renamed '${baseName}' -> '${new_name}'`, "ok");
    },
  );
}

export function openMoveFileDialog(f: any): void {
  const groups = getAllGroupNames().filter((g) => g !== f.group);
  if (!groups.length) {
    logEvent("没有其他可移动的目标 Group。", "error");
    return;
  }
  const sel = el("select", { autofocus: "" }) as HTMLSelectElement;
  for (const g of groups) sel.appendChild(el("option", { value: g, text: g }));
  openTreeModal(
    `移动文件到其他 Group`,
    [
      el("div", { class: "small muted mono", text: `${f.group} / ${f.path}` }),
      el("label", {}, ["目标 Group", sel]),
    ],
    "移动",
    false,
    async () => {
      const to_group = sel.value;
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/move", {
        method: "POST",
        body: JSON.stringify({
          project_path: state.project.project_path,
          target: state.activeTarget.name,
          from_group: f.group,
          to_group,
          file_path: f.resolved_path || f.path,
        }),
      }));
      if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Move file failed: ${msg}`, "error"); return msg; }
      expandedGroups.add(to_group);
      applyUpdatedProject(json.data?.project);
      logEvent(`Moved '${f.path}' to '${to_group}'`, "ok");
    },
  );
}

export function openRemoveFileDialog(f: any): void {
  const diskChk = el("input", { type: "checkbox" }) as HTMLInputElement;
  diskChk.checked = false;
  openTreeModal(
    "从工程移除文件",
    [
      el("div", { class: "meta-box small", text: `确定从 Group "${f.group}" 移除 "${f.path}"？` }),
      el("label", { class: "inline-check small" }, [diskChk, "同时永久删除磁盘上的文件"]),
    ],
    "确认移除",
    true,
    async () => {
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/remove", {
        method: "POST",
        body: JSON.stringify({
          project_path: state.project.project_path,
          target: state.activeTarget.name,
          group_name: f.group,
          file_path: f.resolved_path || f.path,
          delete_from_disk: diskChk.checked,
        }),
      }));
      if (!json.ok) { const msg = json.error?.message || "error"; logEvent(`Remove file failed: ${msg}`, "error"); return msg; }
      if (diskChk.checked && json.data?.removed_path) {
        const key = normalizePathKey(json.data.removed_path);
        const tab = state.openTabs.find((t) => normalizePathKey(t.path) === key);
        if (tab) {
          disposeTabModel(tab);
          state.openTabs = state.openTabs.filter((x) => x !== tab);
          if (state.activeTabPath === tab.path) state.activeTabPath = state.openTabs.at(-1)?.path || null;
          renderEditorTabs();
          syncEditorView(null);
        }
      }
      applyUpdatedProject(json.data?.project);
      logEvent(`Removed '${f.path}' from '${f.group}'`, "ok");
    },
  );
}

async function toggleFileExcluded(f: any): Promise<void> {
  const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/toggle_exclude", {
    method: "POST",
    body: JSON.stringify({
      project_path: state.project.project_path,
      target: state.activeTarget.name,
      group_name: f.group,
      file_path: f.resolved_path || f.path,
      excluded: !f.excluded,
    }),
  }));
  if (!json.ok) { logEvent(`Toggle exclude failed: ${json.error?.message || "error"}`, "error"); return; }
  applyUpdatedProject(json.data?.project);
  logEvent(`${!f.excluded ? "Excluded" : "Included"} '${f.path}' in build`, "ok");
}

async function toggleGroupExcluded(groupName: string, excluded: boolean): Promise<void> {
  const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/toggle_exclude", {
    method: "POST",
    body: JSON.stringify({
      project_path: state.project.project_path,
      target: state.activeTarget.name,
      group_name: groupName,
      excluded,
    }),
  }));
  if (!json.ok) { logEvent(`Toggle group exclude failed: ${json.error?.message || "error"}`, "error"); return; }
  applyUpdatedProject(json.data?.project);
  logEvent(`${excluded ? "Excluded" : "Included"} group '${groupName}' in build`, "ok");
}

function makeExcludeSvgIcon(excluded: boolean): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  if (excluded) {
    const path = document.createElementNS(ns, "path");
    path.setAttribute("fill", "currentColor");
    path.setAttribute("d", "M9 3H7v4H3v2h4v4h2V9h4V7H9V3z");
    svg.appendChild(path);
  } else {
    const circle = document.createElementNS(ns, "circle");
    circle.setAttribute("cx", "8");
    circle.setAttribute("cy", "8");
    circle.setAttribute("r", "6");
    circle.setAttribute("fill", "none");
    circle.setAttribute("stroke", "currentColor");
    circle.setAttribute("stroke-width", "1.6");
    const line = document.createElementNS(ns, "line");
    line.setAttribute("x1", "3.8");
    line.setAttribute("y1", "12.2");
    line.setAttribute("x2", "12.2");
    line.setAttribute("y2", "3.8");
    line.setAttribute("stroke", "currentColor");
    line.setAttribute("stroke-width", "1.6");
    svg.append(circle, line);
  }
  return svg;
}

export function initTreeEvents(): void {
  $("treeAddGroupBtn")?.addEventListener("click", openAddGroupDialog);
  $("treeAddFileBtn")?.addEventListener("click", () => openAddFileDialog(undefined, true));
  const dlg = $("treeActionDialog") as HTMLDialogElement | null;
  const form = document.getElementById("treeActionForm") as HTMLFormElement | null;
  form?.addEventListener("submit", async (e) => {
    const submitter = (e as SubmitEvent).submitter as HTMLButtonElement | null;
    if (submitter?.value === "cancel") return;
    e.preventDefault();
    const fn = pendingTreeAction;
    if (!fn || !dlg) return;
    const okBtn = $("treeActionOkBtn") as HTMLButtonElement;
    okBtn.disabled = true;
    setTreeActionError(null);
    try {
      const errMsg = await fn();
      if (errMsg) {
        setTreeActionError(errMsg);
        return;
      }
      pendingTreeAction = null;
      dlg.close("ok");
    } catch (err) {
      setTreeActionError(String(err));
    } finally {
      okBtn.disabled = false;
    }
  });
  dlg?.addEventListener("close", () => {
    dlg.returnValue = "";
    pendingTreeAction = null;
    setTreeActionError(null);
  });
}

let inspectProjectInFlight = false;
let targetSwitchInFlight = false;

function confirmNewlyDirtyTabs(confirmedDirtyContent: Map<string, string>, phaseHint: string): boolean {
  const newlyDirty = state.openTabs.filter((t) => t.dirty && confirmedDirtyContent.get(t.path) !== t.content);
  if (newlyDirty.length === 0) return true;
  const names = newlyDirty.slice(0, 3).map((t) => t.name).join("、");
  const suffix = newlyDirty.length > 3 ? ` 等 ${newlyDirty.length} 个文件` : "";
  if (!window.confirm(`${phaseHint}以下文件产生了新的未保存修改：${names}${suffix}。\n继续切换将丢弃这些修改，确定继续？`)) {
    return false;
  }
  for (const t of newlyDirty) {
    confirmedDirtyContent.set(t.path, t.content);
  }
  return true;
}

export function syncTargetArtifactState(): void {
  invalidatePendingSymbolLoads();
  state.lastBuildLog = "";
  state.symbolsCache = [];
  state.lastDiagnostics = [];
  state.compiledBuildId = null;
  state.compiledElfPath = "";
  applyDiagnosticsToAllModels();
  const firstArtifact = state.activeTarget?.artifact_candidates?.[0] || "";
  state.elfPath = firstArtifact;
  if (firstArtifact) {
    loadSymbols();
    void rebindScopeChannelsForElf(firstArtifact);
  } else {
    $("symTableBody").replaceChildren();
    $("elfMeta").replaceChildren();
    $("symbolDatalist").replaceChildren();
    $("symCount").textContent = "尚未加载 ELF/AXF";
    syncFirmwareMatchUi();
  }
}

export async function switchActiveTarget(nextTargetName: string): Promise<boolean> {
  const tSel = $("targetSelect") as HTMLSelectElement | null;
  const prevTarget = state.activeTarget;
  const prevName = prevTarget?.name || "";
  if (!state.project || nextTargetName === prevName) return true;
  if (targetSwitchInFlight || inspectProjectInFlight) {
    if (tSel) tSel.value = prevName;
    logEvent("工程或 Target 切换正在进行中，请稍候。", "info");
    return false;
  }
  targetSwitchInFlight = true;
  try {
    const nextTarget = (state.project.targets || []).find((t: any) => t.name === nextTargetName) || null;
    if (state.activeSession) {
      if (!window.confirm("当前有活动调试会话，切换 Target 将断开当前调试连接，确定继续？")) {
        if (tSel) tSel.value = prevName;
        return false;
      }
      const closed = await stopDebugSessionForSwitch();
      if (!closed) {
        if (tSel) tSel.value = prevName;
        logEvent("已中止切换 Target：未能确认关闭当前调试会话。", "error");
        return false;
      }
    }
    state.activeTarget = nextTarget;
    state.targetOptions = null;
    if (nextTarget?.device?.trim()) {
      state.runConfig.chip = nextTarget.device.trim();
      saveRunConfig();
    }
    if (tSel && nextTarget) tSel.value = nextTarget.name;
    unbindWatchChannels(true);
    syncTargetArtifactState();
    renderProjectTree();
    renderPacks();
    indexCppProject(true);
    lspClient.connect(state.project.project_path, state.activeTarget?.name);
    scheduleSaveWorkspaceMemory();
    await refreshMemoryUsage();
    return true;
  } finally {
    targetSwitchInFlight = false;
  }
}

let projectLoadHideTimer = 0;

function setProjectLoadProgress(percent: number | null, label = ""): void {
  const bar = document.getElementById("projectLoadProgress");
  const fill = document.getElementById("projectLoadFill");
  const text = document.getElementById("projectLoadLabel");
  if (!bar) return;
  if (projectLoadHideTimer) {
    window.clearTimeout(projectLoadHideTimer);
    projectLoadHideTimer = 0;
  }
  if (percent === null) {
    bar.hidden = true;
    bar.setAttribute("aria-valuenow", "0");
    if (fill) fill.style.width = "0%";
    if (text) text.textContent = "";
    return;
  }
  const p = Math.max(0, Math.min(100, Math.round(percent)));
  bar.hidden = false;
  bar.setAttribute("aria-valuenow", String(p));
  if (fill) fill.style.width = `${p}%`;
  if (text) text.textContent = label;
}

export async function inspectProject(path: string, target?: string): Promise<void> {
  if (!path.trim()) return;
  if (inspectProjectInFlight) {
    logEvent("工程切换正在进行中，请稍候。", "info");
    return;
  }
  inspectProjectInFlight = true;
  try {
    const prevPath = state.project?.project_path || "";
    const isSwitching = Boolean(prevPath) && normalizeProjectKey(prevPath) !== normalizeProjectKey(path);
    const isSameProjectTargetSwitch = !isSwitching
      && Boolean(prevPath && target && state.activeTarget?.name && target !== state.activeTarget.name);
    const confirmedDirtyContent = new Map<string, string>();
    let confirmedDebugClose = false;
    let confirmedBuildCancel = false;

    if (isSwitching) {
      const dirtyTabs = state.openTabs.filter((t) => t.dirty);
      if (dirtyTabs.length > 0) {
        const names = dirtyTabs.slice(0, 3).map((t) => t.name).join("、");
        const suffix = dirtyTabs.length > 3 ? ` 等 ${dirtyTabs.length} 个文件` : "";
        if (!window.confirm(`以下文件有未保存修改：${names}${suffix}。\n切换工程将丢弃未保存修改，确定继续？`)) {
          return;
        }
        for (const t of dirtyTabs) {
          confirmedDirtyContent.set(t.path, t.content);
        }
      }
      if (state.activeSession) {
        if (!window.confirm("当前有活动调试会话，切换工程将断开当前调试连接，确定继续？")) {
          return;
        }
        confirmedDebugClose = true;
      }
      if (state.isBuilding) {
        if (!window.confirm("当前有活动构建任务，切换工程将取消构建，确定继续？")) {
          return;
        }
        confirmedBuildCancel = true;
      }
    } else if (isSameProjectTargetSwitch && state.activeSession) {
      if (!window.confirm("当前有活动调试会话，切换 Target 将断开当前调试连接，确定继续？")) {
        return;
      }
      confirmedDebugClose = true;
    }

    const saved = getSavedWorkspace(path);
    setProjectLoadProgress(15, "正在解析工程配置…");
    logEvent(`Inspecting project: ${path}`);
    const { json } = await api("/api/project/inspect", {
      method: "POST",
      body: JSON.stringify({ path: path.trim(), target: target || undefined }),
    });
    if (!json.ok) {
      setProjectLoadProgress(null);
      logEvent(`Inspect failed: ${json.error?.message || "unknown"}`, "error");
      return;
    }
    if (isSwitching) {
      // Checkpoint 1: re-verify edits/build/debug before async teardown.
      if (!confirmNewlyDirtyTabs(confirmedDirtyContent, "在切换工程等待期间，")) return;
      if (state.isBuilding && !confirmedBuildCancel) {
        if (!window.confirm("当前有活动构建任务，切换工程将取消构建，确定继续？")) return;
        confirmedBuildCancel = true;
      }
      if (state.activeSession && !confirmedDebugClose) {
        if (!window.confirm("当前有活动调试会话，切换工程将断开当前调试连接，确定继续？")) return;
        confirmedDebugClose = true;
      }

      await saveWorkspaceMemoryNow();
      if (state.isBuilding) {
        await cancelActiveBuild();
      }
      if (state.activeSession) {
        const closed = await stopDebugSessionForSwitch();
        if (!closed) {
          logEvent("已中止切换工程：未能确认关闭当前调试会话。", "error");
          return;
        }
      }

      // Checkpoint 2: synchronous check right before disposing open models (no await between check & dispose).
      if (!confirmNewlyDirtyTabs(confirmedDirtyContent, "在断开会话/停止构建期间，")) return;

      resetBuildOutputForSwitch();
      state.elfPath = "";
      state.compiledBuildId = null;
      state.compiledElfPath = "";
      state.symbolsCache = [];
      state.openTabs.forEach(disposeTabModel);
      state.openTabs = [];
      state.activeTabPath = null;
      unbindWatchChannels(false);
      renderEditorTabs();
      syncEditorView(null);
      syncFirmwareMatchUi();
    } else if (isSameProjectTargetSwitch && state.activeSession) {
      if (!confirmedDebugClose && !window.confirm("当前有活动调试会话，切换 Target 将断开当前调试连接，确定继续？")) {
        return;
      }
      const closed = await stopDebugSessionForSwitch();
      if (!closed) {
        logEvent("已中止切换 Target：未能确认关闭当前调试会话。", "error");
        return;
      }
    }
    setProjectLoadProgress(45, "正在刷新工程树与目标配置…");
    state.project = json.data;
    markProjectConfigSaved();
    state.targetOptions = null;
    state.runConfig.whitelist_path = saved?.whitelistPath || "";
    if (isSwitching) {
      state.runConfig.elf_path = "";
      state.runConfig.flash_flm = "";
      state.runConfig.flash_dbgconf = "";
    }
    state.svdPath = "";
    state.svdRegisters = [];
    const tSel = $("targetSelect") as HTMLSelectElement;
    tSel.replaceChildren();
    const targets = state.project.targets || [];
    targets.forEach((t: any) => tSel.appendChild(el("option", { value: t.name, text: t.name })));
    const preferredTarget = !target && saved?.activeTarget
      ? targets.find((t: any) => t.name === saved.activeTarget)
      : targets.find((t: any) => target && t.name === target);
    state.activeTarget = preferredTarget || targets[0] || null;
    if (state.activeTarget) tSel.value = state.activeTarget.name;
    const nextChip = saved?.chip?.trim() || state.activeTarget?.device?.trim() || "";
    if (nextChip || isSwitching) {
      state.runConfig.chip = nextChip;
      saveRunConfig();
    }
    renderProjectTree();
    loadPacks();
    loadGitStatus();
    void refreshMcpInfo();
    setProjectLoadProgress(70, "正在加载符号与内存分布…");
    syncTargetArtifactState();
    await refreshMemoryUsage();
    setProjectLoadProgress(90, "正在恢复工作区…");
    const shouldRestore = isSwitching || (!prevPath && state.openTabs.length === 0 && state.watch1.length === 0 && state.watch2.length === 0);
    if (shouldRestore) {
      const entry = getSavedWorkspace(state.project.project_path);
      await restoreWorkspaceEntry(entry, {
        openFile: (p) => openEditorFile(p, null, null, false),
        addWatch,
        renderWatchTables,
        setActiveTab: (p) => {
          state.activeTabPath = p;
          renderEditorTabs();
          syncEditorView(null);
        },
      });
    }
    scheduleSaveWorkspaceMemory();
    setProjectLoadProgress(100, "工程加载完成");
    projectLoadHideTimer = window.setTimeout(() => setProjectLoadProgress(null), 280);
    logEvent(`Loaded ${state.project.targets?.length || 0} target(s).`, "ok");
    indexCppProject(false);
    lspClient.connect(state.project.project_path, state.activeTarget?.name);
  } finally {
    inspectProjectInFlight = false;
    if (!projectLoadHideTimer) setProjectLoadProgress(null);
  }
}

export async function indexCppProject(force: boolean): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath) return;
  const { json } = await api("/api/lang/index", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target: state.activeTarget?.name || undefined,
      force: Boolean(force),
    }),
  });
  if (json.ok && json.data) {
    state.langIndexed = true;
    logEvent(`C/C++ index ready: ${json.data.file_count} files, ${json.data.symbol_count} symbols.`, "ok");
  }
}

export function renderProjectTree(): void {
  const meta = $("targetMeta");
  const tree = $("projectTree");
  tree.replaceChildren();
  const t = state.activeTarget;
  const keil = isKeilProject();
  if ($("treeAddGroupBtn")) $("treeAddGroupBtn").disabled = !keil;
  if ($("treeAddFileBtn")) $("treeAddFileBtn").disabled = !keil;
  if ($("openMigrateBtn")) $("openMigrateBtn").disabled = !keil;
  if (!t) { meta.textContent = "未找到目标。"; return; }
  const kindLabel = state.project?.kind === "cmsis_solution"
    ? "CMSIS Solution"
    : state.project?.kind === "native_cmake"
      ? "CMake"
      : "Keil5";
  const metaNodes: Node[] = [
    el("div", { text: `${kindLabel} · Device: ${t.device || "unknown"}${t.compiler ? ` · ${t.compiler}` : ""}` }),
    el("div", { text: `Files: ${t.files?.length || 0} · Defines: ${t.defines?.length || 0}` }),
  ];
  const iocs: string[] = state.project?.ioc_candidates || [];
  if (iocs.length > 0) {
    const firstIocName = iocs[0].split(/[\\/]/).pop() || iocs[0];
    metaNodes.push(el("button", {
      type: "button",
      class: "meta-ioc-link mono",
      text: `CubeMX: ${firstIocName}${iocs.length > 1 ? ` (+${iocs.length - 1})` : ""}`,
      title: iocs.join("\n"),
      onclick: () => void openCubeMxDialog(),
    }));
  }
  const missingPacks: any[] = state.project?.missing_packs || [];
  if (missingPacks.length > 0) {
    metaNodes.push(el("div", {
      class: "small sev-error",
      text: `缺失 Pack: ${missingPacks.map((p) => `${p.vendor}::${p.name}`).join(", ")}`,
    }));
  }
  const missingTools: string[] = state.project?.missing_tools || [];
  if (missingTools.length > 0) {
    metaNodes.push(el("div", {
      class: "small sev-warning",
      text: `缺失工具: ${missingTools.join(", ")}`,
    }));
  }
  meta.replaceChildren(...metaNodes);
  const groups = new Map<string, any[]>();
  for (const g of t.groups || []) {
    if (g && !groups.has(g)) groups.set(g, []);
  }
  for (const f of t.files || []) {
    if (!groups.has(f.group)) groups.set(f.group, []);
    groups.get(f.group)!.push(f);
  }
  for (const [gName, files] of groups.entries()) {
    const det = el("details", { class: "tree-group" }) as HTMLDetailsElement;
    if (expandedGroups.has(gName) || groups.size <= 3) det.open = true;

    const groupTitle = `${gName} (${files.length})`;
    const labelSpan = el("span", { class: "tree-group-label", text: groupTitle, title: groupTitle });
    let folderIconEl = createFolderIcon(gName, det.open);
    const summary = el("summary", { title: groupTitle }, [
      folderIconEl,
      labelSpan,
    ]);
    det.addEventListener("toggle", () => {
      if (det.open) expandedGroups.add(gName);
      else expandedGroups.delete(gName);
      const nextIcon = createFolderIcon(gName, det.open);
      if (folderIconEl && nextIcon) {
        folderIconEl.replaceWith(nextIcon);
        folderIconEl = nextIcon;
      } else if (nextIcon) {
        summary.insertBefore(nextIcon, labelSpan);
        folderIconEl = nextIcon;
      } else if (folderIconEl) {
        folderIconEl.remove();
        folderIconEl = null;
      }
    });
    const groupExcluded = (t.excluded_groups || []).some(
      (eg: string) => eg.toLowerCase() === gName.toLowerCase(),
    );
    const groupMenuItems = () => [
      { label: "新建/添加文件…", run: () => openAddFileDialog(gName, true) },
      { label: "添加已有文件…", run: () => openAddFileDialog(gName, false) },
      { label: "", sep: true, run: () => {} },
      {
        label: groupExcluded ? "恢复 Group 参与编译" : "排除整个 Group 编译",
        run: () => void toggleGroupExcluded(gName, !groupExcluded),
      },
      { label: "重命名 Group…", run: () => openRenameGroupDialog(gName) },
      { label: "删除 Group…", danger: true, run: () => openDeleteGroupDialog(gName, files.length) },
    ];
    if (keil) {
      const gExBtn = el("button", {
        type: "button",
        class: groupExcluded ? "tree-act-btn tree-act-include" : "tree-act-btn tree-act-exclude",
        title: groupExcluded ? "恢复 Group 参与编译 (Include in Build)" : "排除整个 Group 编译 (Exclude from Build)",
        "aria-label": groupExcluded ? `恢复 Group ${gName} 编译` : `排除 Group ${gName} 编译`,
        onclick: (e: MouseEvent) => {
          e.preventDefault();
          e.stopPropagation();
          void toggleGroupExcluded(gName, !groupExcluded);
        },
      }, [makeExcludeSvgIcon(groupExcluded)]);
      const moreBtn = el("button", {
        type: "button",
        class: "tree-more-btn",
        text: "⋯",
        "aria-label": `${gName} Group 操作`,
        onclick: (e: MouseEvent) => {
          e.preventDefault();
          e.stopPropagation();
          showTreeContextMenu(moreBtn, e.clientX, e.clientY, groupMenuItems());
        },
      });
      summary.addEventListener("contextmenu", (e: MouseEvent) => {
        e.preventDefault();
        showTreeContextMenu(null, e.clientX, e.clientY, groupMenuItems());
      });
      summary.className = groupExcluded ? "tree-group-head excluded" : "tree-group-head";
      summary.appendChild(gExBtn);
      summary.appendChild(moreBtn);
      det.appendChild(summary);
    } else {
      det.appendChild(summary);
    }

    for (const f of files) {
      const base = f.path.split(/[\\/]/).pop() || f.path;
      const iconWrap = el("span", { class: f.excluded ? "tree-icon-wrap is-excluded" : "tree-icon-wrap" }, [
        createFileIcon(base),
      ]);
      const fBtn = el("button", {
        type: "button",
        class: f.excluded ? "tree-file excluded" : "tree-file",
        title: f.resolved_path,
        onclick: () => openEditorFile(f.resolved_path, null, null),
      }, [
        iconWrap,
        el("span", { class: "tree-file-name", text: base }),
      ]);
      if (keil) {
        const fileMenuItems = () => [
          { label: "打开文件", run: () => openEditorFile(f.resolved_path, null, null) },
          { label: "", sep: true, run: () => {} },
          { label: "重命名…", run: () => openRenameFileDialog(f) },
          { label: "移动到其他 Group…", run: () => openMoveFileDialog(f) },
          { label: "编辑编译选项 (Options for File)…", run: () => void openFileOptionsDialog(f) },
          { label: f.excluded ? "恢复参与编译" : "排除编译 (Exclude)", run: () => toggleFileExcluded(f) },
          { label: "", sep: true, run: () => {} },
          { label: "从工程移除…", danger: true, run: () => openRemoveFileDialog(f) },
        ];
        const fExBtn = el("button", {
          type: "button",
          class: f.excluded ? "tree-act-btn tree-act-include" : "tree-act-btn tree-act-exclude",
          title: f.excluded ? "恢复参与编译 (Include in Build)" : "排除编译 (Exclude from Build)",
          "aria-label": f.excluded ? `恢复 ${base} 编译` : `排除 ${base} 编译`,
          onclick: (e: MouseEvent) => {
            e.preventDefault();
            e.stopPropagation();
            void toggleFileExcluded(f);
          },
        }, [makeExcludeSvgIcon(Boolean(f.excluded))]);
        const fMore = el("button", {
          type: "button",
          class: "tree-more-btn",
          text: "⋯",
          "aria-label": `${base} 文件操作`,
          onclick: (e: MouseEvent) => {
            e.preventDefault();
            e.stopPropagation();
            showTreeContextMenu(fMore, e.clientX, e.clientY, fileMenuItems());
          },
        });
        fBtn.addEventListener("contextmenu", (e: MouseEvent) => {
          e.preventDefault();
          showTreeContextMenu(null, e.clientX, e.clientY, fileMenuItems());
        });
        det.appendChild(el("div", { class: "tree-file-row" }, [fBtn, fExBtn, fMore]));
      } else {
        det.appendChild(fBtn);
      }
    }
    tree.appendChild(det);
  }
}

export async function refreshMemoryUsage(): Promise<void> {
  const box = $("memoryUsageBox");
  const projPath = state.project?.project_path || "";
  const target = state.activeTarget?.name || undefined;
  if (!projPath && !state.elfPath && !state.lastBuildLog) {
    box.hidden = true;
    return;
  }
  const { json } = await api("/api/project/memory", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath || undefined,
      target,
      elf_path: state.elfPath || undefined,
      raw_log: state.lastBuildLog || undefined,
    }),
  });
  if (!json.ok || !json.data || json.data.source === "none") {
    box.hidden = true;
    return;
  }
  const m = json.data;
  box.hidden = false;
  $("memSourceTag").textContent = m.source === "keil_program_size" ? "Keil Map" : "ELF";

  const barClass = (pct: number) => (pct >= 90 ? "err" : pct >= 75 ? "warn" : "ok");
  const fPct = m.flash_total_bytes > 0 ? Math.min(100, m.flash_percent) : 0;
  const rPct = m.ram_total_bytes > 0 ? Math.min(100, m.ram_percent) : 0;

  const flashText = m.flash_total_bytes > 0
    ? `${fmtBytes(m.flash_used_bytes)} / ${fmtBytes(m.flash_total_bytes)} (${m.flash_percent.toFixed(1)}%)`
    : fmtBytes(m.flash_used_bytes);
  $("memFlashText").textContent = flashText;
  $("memFlashText").title = flashText;
  $("memFlashBar").className = `mem-bar-fill ${barClass(m.flash_percent)}`;
  $("memFlashBar").style.width = `${fPct.toFixed(1)}%`;

  const ramText = m.ram_total_bytes > 0
    ? `${fmtBytes(m.ram_used_bytes)} / ${fmtBytes(m.ram_total_bytes)} (${m.ram_percent.toFixed(1)}%)`
    : fmtBytes(m.ram_used_bytes);
  $("memRamText").textContent = ramText;
  $("memRamText").title = ramText;
  $("memRamBar").className = `mem-bar-fill ${barClass(m.ram_percent)}`;
  $("memRamBar").style.width = `${rPct.toFixed(1)}%`;

  const breakdownText = m.code_bytes != null
    ? `Code:${fmtBytes(m.code_bytes)} RO:${fmtBytes(m.ro_data_bytes)} RW:${fmtBytes(m.rw_data_bytes)} ZI:${fmtBytes(m.zi_data_bytes)}`
    : "";
  $("memBreakdown").textContent = breakdownText;
  $("memBreakdown").title = breakdownText;
}



export async function openNativeDialog(kind = "project"): Promise<void> {
  const initial_dir = state.project?.base_dir || undefined;
  const { json } = await api("/api/dialog/open", {
    method: "POST",
    body: JSON.stringify({ kind, initial_dir }),
  });
  if (!json.ok || json.data?.cancelled || !json.data?.path) return;
  const chosen = json.data.path as string;
  const lower = chosen.toLowerCase();
  const isProjFile = kind === "project"
    || lower.endsWith(".uvprojx")
    || lower.endsWith("\\cmakepresets.json")
    || lower.endsWith("/cmakepresets.json")
    || lower.endsWith("\\cmakelists.txt")
    || lower.endsWith("/cmakelists.txt");
  if (isProjFile) {
    await inspectProject(json.data.project_path || chosen);
  } else if (lower.endsWith(".axf") || lower.endsWith(".elf")) {
    state.elfPath = chosen;
    loadSymbols();
    refreshMemoryUsage();
    logEvent(`Selected firmware: ${chosen}`, "ok");
  } else {
    await openEditorFile(chosen, 1, null, true);
  }
}

export async function generateCompileCommands(): Promise<void> {
  const path = state.project?.project_path;
  if (!path) return;
  const { json } = await api("/api/lang/compile_commands", {
    method: "POST",
    body: JSON.stringify({ project_path: path, target: state.activeTarget?.name || undefined }),
  });
  if (json.ok) {
    logEvent(`Generated compile_commands.json (${json.data.entries} entries) at ${json.data.path}`, "ok");
  } else {
    logEvent(`compile_commands failed: ${json.error?.message || "error"}`, "error");
  }
}

function parseHexNum(s: string | undefined): number | undefined {
  if (!s) return undefined;
  const t = s.trim();
  if (!t) return undefined;
  const n = Number.parseInt(t, t.toLowerCase().startsWith("0x") ? 16 : 10);
  return Number.isFinite(n) && n >= 0 ? n : undefined;
}

export async function loadActiveTargetOptionsSilent(): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath || !projPath.toLowerCase().endsWith(".uvprojx")) return;
  const { json } = await api("/api/project/options/get", {
    method: "POST",
    body: JSON.stringify({ path: projPath, target: state.activeTarget?.name || undefined }),
  });
  if (json.ok && json.data) {
    state.targetOptions = json.data;
  }
}

export function getActiveFlashOptionsFromSetup(): any {
  const ds = state.targetOptions?.debug?.driver_setup;
  const f = ds?.flash;
  const p = ds?.pack;
  const d = ds?.debug;
  return {
    verify: f ? Boolean(f.verify) : true,
    preverify: false,
    reset_and_run: f ? Boolean(f.reset_and_run) : true,
    erase_mode: f?.erase_mode || "erase_sectors",
    flm_path: f?.algorithms?.[0]?.path || undefined,
    ram_start: parseHexNum(f?.ram_start),
    ram_size: parseHexNum(f?.ram_size),
    dbgconf_path: p?.enable_dbgconf && p?.dbgconf_path ? p.dbgconf_path : undefined,
    dbgconf_stop_on_error: Boolean(p?.stop_on_error),
    protocol: d?.port || undefined,
    speed_khz: d?.max_clock_khz || 5000,
  };
}

export async function showFlashPlan(): Promise<void> {
  const eff = resolveEffectiveRunConfig();
  const elf = eff.elf_path;
  const probe = eff.probe_serial || "sim-plan";
  const chip = eff.chip || "STM32H723VGTx";
  if (!elf) {
    $("flashPlanBody").textContent = "未找到 ELF/AXF 产物。请先构建或打开含产物的工程。";
    ($("flashPlanDialog") as HTMLDialogElement).showModal();
    return;
  }
  const { json } = await api("/api/flash/plan", {
    method: "POST",
    body: JSON.stringify({
      elf_path: elf,
      probe_serial: probe,
      chip,
      verify: eff.flash_verify,
      reset_and_run: eff.flash_reset_and_run,
      erase_mode: eff.flash_erase_mode,
      flm_path: eff.flash_flm || undefined,
      ram_start: eff.ram_start,
      ram_size: eff.ram_size,
      dbgconf_path: eff.flash_dbgconf || undefined,
      dbgconf_stop_on_error: eff.flash_dbgconf_stop,
      protocol: eff.protocol,
      speed_khz: eff.flash_clock_khz,
    }),
  });
  if (!json.ok) {
    $("flashPlanBody").textContent = `计划生成失败: ${json.error?.message || "unknown"}`;
  } else {
    $("flashPlanBody").textContent = JSON.stringify(json.data, null, 2);
  }
  ($("flashPlanDialog") as HTMLDialogElement).showModal();
}

let flashingInFlight = false;

export async function executeFlashDownload(skipConfirm = false): Promise<void> {
  if (flashingInFlight) return;
  if (!state.targetOptions && state.project?.project_path?.toLowerCase().endsWith(".uvprojx")) {
    await loadActiveTargetOptionsSilent();
  }
  if (!state.availableProbes.length) {
    await refreshProbeDropdowns();
  }
  const eff = resolveEffectiveRunConfig();
  const isUvprojx = Boolean(state.project?.project_path?.toLowerCase().endsWith(".uvprojx"));
  const dlBtn = $("flashDownloadBtn") as HTMLButtonElement | null;

  if (eff.flash_backend === "uv4" && isUvprojx) {
    const project_path = state.project.project_path;
    const target = state.activeTarget?.name || undefined;
    const probe_serial = eff.probe_serial || undefined;
    if (!skipConfirm && !window.confirm(`确认通过 Keil UV4 烧录目标？\n工程: ${project_path}\nTarget: ${target || "default"}`)) {
      logEvent("UV4 flash cancelled by user.", "info");
      return;
    }
    flashingInFlight = true;
    if (dlBtn) dlBtn.disabled = true;
    try {
      openOutputPanel();
      appendOutputLine(`[${tsNow()}] *** Keil UV4 -f Download started: ${project_path} (target=${target || "default"}) ***`);
      $("buildOutputStatus").textContent = "UV4 Flashing…";
      const prog = createOutputAsciiProgress("UV4", true);
      let ok = false;
      let summary = "";
      try {
        const { json } = await api("/api/flash/uv4", {
          method: "POST",
          body: JSON.stringify({ project_path, target, probe_serial, confirm: true }),
        });
        if (!json.ok) {
          summary = json.error?.message || "unknown";
          prog.finish(false, summary);
          appendOutputLine(`*** Keil UV4 Flash FAILED: ${json.error?.code || ""} ${summary} ***`);
          if (json.error?.details?.log) appendOutputLine(String(json.error.details.log));
          $("buildOutputStatus").textContent = "UV4 Flash failed";
          logEvent(`UV4 flash failed: ${summary}`, "error");
          return;
        }
        const r = json.data;
        ok = true;
        summary = `UV4 ${r.duration_ms}ms`;
        prog.finish(true, summary);
        appendOutputLine(`*** Keil UV4 Flash SUCCEEDED: ${r.duration_ms}ms ***`);
        if (r.log) appendOutputLine(String(r.log).trim());
        $("buildOutputStatus").textContent = `UV4 Flashed (${r.duration_ms}ms)`;
        logEvent(`Keil UV4 flash succeeded (${r.duration_ms}ms)`, "ok");
        await refreshLiveStatus();
      } finally {
        if (!ok) prog.finish(false, summary || "cancelled");
      }
    } finally {
      flashingInFlight = false;
      if (dlBtn) dlBtn.disabled = false;
    }
    return;
  }

  if (!eff.elf_path || !eff.probe_serial || !eff.chip) {
    logEvent("缺少探针、芯片或 ELF 路径，请在目标选项 -> Utilities 中配置。", "error");
    await openTargetOptions("opt-tab-utilities");
    return;
  }

  const payload = {
    elf_path: eff.elf_path,
    probe_serial: eff.probe_serial,
    chip: eff.chip,
    verify: eff.flash_verify,
    preverify: eff.flash_preverify,
    reset_and_run: eff.flash_reset_and_run,
    erase_mode: eff.flash_erase_mode || "erase_sectors",
    flm_path: eff.flash_flm || undefined,
    ram_start: eff.ram_start,
    ram_size: eff.ram_size,
    dbgconf_path: eff.flash_dbgconf || undefined,
    dbgconf_stop_on_error: eff.flash_dbgconf_stop,
    protocol: eff.protocol,
    speed_khz: eff.flash_clock_khz || 5000,
    confirm: true,
  };

  if (!skipConfirm && !window.confirm(`确认烧录固件到设备？\n固件: ${eff.elf_path}\n芯片: ${eff.chip}\n探针: ${eff.probe_serial}`)) {
    logEvent("Flash download cancelled by user.", "info");
    return;
  }

  flashingInFlight = true;
  if (dlBtn) dlBtn.disabled = true;
  try {
    openOutputPanel();
    appendOutputLine(`[${tsNow()}] *** Flash Download started: ${payload.elf_path} -> ${payload.chip} (${payload.probe_serial}, SWD=${payload.speed_khz}kHz, preverify=${payload.preverify}) ***`);
    $("buildOutputStatus").textContent = "Flashing…";
    const prog = createOutputAsciiProgress("CONNECT", false);
    let ok = false;
    let summary = "";
    try {
      const { json } = await api("/api/flash/apply", { method: "POST", body: JSON.stringify(payload) });
      if (!json.ok) {
        summary = json.error?.message || "unknown";
        prog.finish(false, summary);
        appendOutputLine(`*** Flash Download FAILED: ${json.error?.code || ""} ${summary} ***`);
        $("buildOutputStatus").textContent = "Flash failed";
        logEvent(`Flash download failed: ${summary}`, "error");
        return;
      }
      const r = json.data;
      const t = r.timings;
      const speedInfo = t ? ` · ${(t.kb_per_sec || 0).toFixed(1)} KB/s${t.actual_speed_khz ? ` · SWD=${t.actual_speed_khz}kHz` : ""}` : "";
      ok = true;
      summary = `${(r.bytes_written / 1024).toFixed(1)} KB`;
      prog.finish(true, summary);
      appendOutputLine(`*** Flash Download SUCCEEDED: ${r.bytes_written}B, verified=${r.verified}, reset=${r.reset_issued}, ${r.duration_ms}ms${speedInfo} ***`);
      if (t) {
        appendOutputLine(`  Timings: connect=${t.connect_ms}ms dbgconf=${t.dbgconf_ms}ms erase=${t.erase_ms}ms program=${t.program_ms}ms verify=${t.verify_ms}ms reset=${t.reset_ms}ms`);
      }
      if (r.flm_algorithm) appendOutputLine(`  FLM Algorithm: ${r.flm_algorithm}`);
      if (r.log) appendOutputLine(`  ${r.log}`);
      if (r.dbgconf_report) {
        appendOutputLine(`  .dbgconf: ${r.dbgconf_report.applied_writes} register write(s), ${r.dbgconf_report.errors?.length || 0} error(s)`);
      }
      $("buildOutputStatus").textContent = `Flashed (${r.duration_ms}ms)`;
      logEvent(`Flash download succeeded (${r.bytes_written}B, verified=${r.verified}${speedInfo})`, "ok");
      await refreshLiveStatus();
    } finally {
      if (!ok) prog.finish(false, summary || "cancelled");
    }
  } finally {
    flashingInFlight = false;
    if (dlBtn) dlBtn.disabled = false;
  }
}

function createOutputAsciiProgress(initialLabel: string, indeterminate = false) {
  const box = $("rawBuildLog");
  let baseText = "";
  if (box) {
    baseText = box.textContent || "";
    if (baseText && !baseText.endsWith("\n")) baseText += "\n";
  }
  const BAR_WIDTH = 28;
  const SPIN = ["-", "\\", "|", "/"];
  const startedAt = Date.now();
  let stopped = false;
  let tick = 0;
  let polling = false;
  let phase = initialLabel;
  let detail = "";
  let percent = 0;
  let useIndeterminate = indeterminate;

  const formatLine = (bar: string, pctStr: string, label: string, info: string, tail: string) => {
    const padded = label.padEnd(8, " ").slice(0, 8);
    return `  [${bar}] ${pctStr}  ${padded} ${info}${tail}`;
  };

  const render = () => {
    if (stopped || !box) return;
    const elapsedSec = ((Date.now() - startedAt) / 1000).toFixed(1) + "s";
    const spin = SPIN[tick % SPIN.length];
    let bar: string;
    let pctStr: string;
    if (useIndeterminate && percent <= 0) {
      const seg = 5;
      const span = BAR_WIDTH - seg;
      const cycle = span * 2;
      const raw = tick % cycle;
      const pos = raw <= span ? raw : cycle - raw;
      bar = ".".repeat(pos) + "<===>" + ".".repeat(span - pos);
      pctStr = " --%";
    } else {
      const p = Math.max(0, Math.min(100, Math.round(percent)));
      const filled = Math.round((p / 100) * BAR_WIDTH);
      if (filled <= 0) bar = ".".repeat(BAR_WIDTH);
      else if (filled >= BAR_WIDTH) bar = "=".repeat(BAR_WIDTH);
      else bar = "=".repeat(filled - 1) + ">" + ".".repeat(BAR_WIDTH - filled);
      pctStr = String(p).padStart(3, " ") + "%";
    }
    const line = formatLine(bar, pctStr, phase, detail, `${detail ? "  " : ""}${spin}  ${elapsedSec}`);
    box.textContent = baseText + line + "\n";
    box.scrollTop = box.scrollHeight;
    const st = $("buildOutputStatus");
    if (st) st.textContent = `${phase} ${pctStr.trim()} (${elapsedSec})`;
  };

  render();
  const tickTimer = window.setInterval(() => {
    tick++;
    render();
  }, 100);

  const pollTimer = window.setInterval(async () => {
    if (stopped || polling) return;
    polling = true;
    try {
      const { json } = await api("/api/flash/progress");
      if (!stopped && json?.ok && json.data) {
        const d = json.data;
        if (d.active || d.percent > 0) {
          if (d.phase) phase = String(d.phase).toUpperCase();
          if (typeof d.detail === "string") detail = d.detail;
          if (typeof d.percent === "number") {
            percent = Math.max(0, Math.min(100, d.percent));
            if (percent > 0) useIndeterminate = false;
          }
          render();
        }
      }
    } catch {
      // Ignore transient poll errors while flash request is in flight.
    } finally {
      polling = false;
    }
  }, 120);

  return {
    finish(ok: boolean, summaryDetail = "") {
      if (stopped) return;
      stopped = true;
      window.clearInterval(tickTimer);
      window.clearInterval(pollTimer);
      if (!box) return;
      const elapsedSec = ((Date.now() - startedAt) / 1000).toFixed(1) + "s";
      const bar = ok
        ? "=".repeat(BAR_WIDTH)
        : "!".repeat(Math.max(4, Math.round((Math.max(10, percent) / 100) * BAR_WIDTH))).padEnd(BAR_WIDTH, ".");
      const pctStr = ok ? "100%" : "FAIL";
      const label = ok ? "DONE" : "ERROR";
      const info = summaryDetail || detail || "";
      const line = formatLine(bar, pctStr, label, info, `${info ? "  " : ""}${elapsedSec}`);
      box.textContent = baseText + line + "\n";
      box.scrollTop = box.scrollHeight;
    },
  };
}

export function initFlashDownloadEvents(): void {
  const planDlg = $("flashPlanDialog") as HTMLDialogElement | null;
  planDlg?.addEventListener("close", () => {
    const val = planDlg.returnValue;
    planDlg.returnValue = "";
    if (val === "open_download") executeFlashDownload(true);
  });
}

export async function openFlashEraseDialog(): Promise<void> {
  await refreshProbeDropdowns();
  const eff = resolveEffectiveRunConfig();
  const eraseProbe = $("eraseProbe");
  if (eraseProbe && eff.probe_serial && Array.from(eraseProbe.options as HTMLOptionsCollection).some((o) => o.value === eff.probe_serial)) {
    eraseProbe.value = eff.probe_serial;
  }
  $("eraseChip").value = eff.chip || "STM32H723VGTx";
  ($("flashEraseDialog") as HTMLDialogElement).showModal();
}

export function initFlashEraseEvents(): void {
  const dlg = $("flashEraseDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  dlg.addEventListener("close", async () => {
    const val = dlg.returnValue;
    dlg.returnValue = "";
    if (val !== "erase") return;
    const probe_serial = $("eraseProbe").value;
    const chip = $("eraseChip").value.trim();
    if (!probe_serial || !chip) {
      logEvent("Flash erase cancelled: missing probe or chip.", "error");
      return;
    }
    openOutputPanel();
    appendOutputLine(`[${tsNow()}] *** Flash Erase started: Probe=${probe_serial}, Chip=${chip} ***`);
    $("buildOutputStatus").textContent = "Erasing…";
    const prog = createOutputAsciiProgress("ERASE", true);
    let ok = false;
    let summary = "";
    try {
      const { json } = await api("/api/flash/erase", {
        method: "POST",
        body: JSON.stringify({ probe_serial, chip, confirm: true }),
      });
      if (!json.ok) {
        summary = json.error?.message || "unknown";
        prog.finish(false, summary);
        appendOutputLine(`*** Flash Erase FAILED: ${json.error?.code || ""} ${summary} ***`);
        $("buildOutputStatus").textContent = "Erase failed";
        logEvent(`Flash erase failed: ${summary}`, "error");
        return;
      }
      const ms = json.data?.duration_ms ?? 0;
      ok = true;
      summary = `Erased (${ms}ms)`;
      prog.finish(true, summary);
      appendOutputLine(`*** Flash Erase SUCCEEDED (erased_all=${json.data?.erased_all}, ${ms}ms) ***`);
      $("buildOutputStatus").textContent = `Erased (${ms}ms)`;
      logEvent(`Flash erase succeeded on ${probe_serial} (${ms}ms)`, "ok");
      await refreshLiveStatus();
    } finally {
      if (!ok) prog.finish(false, summary || "cancelled");
    }
  });
}
