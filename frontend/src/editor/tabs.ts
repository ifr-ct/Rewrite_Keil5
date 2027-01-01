import { createFileIcon } from "../core/fileIcons";
import {
  $,
  api,
  displayPath,
  el,
  logEvent,
  normalizePathKey,
  pushNavHistory,
  state,
  updateNavButtons,
} from "../core/state";
import type { OpenTab } from "../core/types";
import { showDiagBanner } from "../core/shell";
import {
  applyDiagnosticsToTab,
  closeConflictDiffEditor,
  detectMonacoLanguage,
  disposeTabModel,
  getMonacoEditor,
  isSyncingModelNow,
  openConflictDiffEditor,
  pathToMonacoUri,
  setSyncingModel,
  syncEditorDecorations,
  unmarkPreviewModel,
} from "./monaco";
import {
  enterExternalConflict,
  markTabSaving,
  syncConflictBannerForActiveTab,
  unmarkTabSaving,
} from "./externalSync";
import { lspClient } from "./lsp";
import { indexCppProject } from "../project/project";
import { scheduleSaveWorkspaceMemory } from "../core/workspaceMemory";

export function getCaretContext(): { lineNum: number; lineText: string; symbol: string } {
  const ed = getMonacoEditor();
  const model = ed?.getModel();
  const pos = ed?.getPosition();
  if (!model || !pos) return { lineNum: 1, lineText: "", symbol: "" };
  const lineText = model.getLineContent(pos.lineNumber) || "";
  const word = model.getWordAtPosition(pos);
  return { lineNum: pos.lineNumber, lineText, symbol: word?.word || "" };
}

export function jumpToLine(lineNo: number, colStart?: number | null, matchLen?: number | null): void {
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  const monacoEditor = getMonacoEditor();
  if (!tab || !lineNo || lineNo < 1 || !monacoEditor || !window.monaco) return;
  const model = tab.model || monacoEditor.getModel();
  if (!model) return;
  const line = Math.max(1, Math.min(lineNo, model.getLineCount()));
  const lineLen = model.getLineMaxColumn(line) - 1;
  const col = colStart && colStart > 0 ? Math.min(colStart, lineLen + 1) : 1;
  const endCol = matchLen && matchLen > 0 ? Math.min(col + matchLen, lineLen + 1) : col;
  monacoEditor.setSelection(new window.monaco.Range(line, col, line, endCol));
  monacoEditor.revealLineInCenter(line);
  monacoEditor.focus();
  $("cursorStatus").textContent = `Ln ${line}, Col ${col}`;
}

export const SCOPE_TAB_PATH = "__studio_scope__";

export function openScopeTab(): void {
  const monacoEditor = getMonacoEditor();
  const cur = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (cur && cur.kind !== "scope" && monacoEditor && !cur.diffMode && monacoEditor.getModel() === cur.model) {
    cur.viewState = monacoEditor.saveViewState();
  }
  let tab = state.openTabs.find((t) => t.path === SCOPE_TAB_PATH);
  if (!tab) {
    tab = {
      path: SCOPE_TAB_PATH,
      name: "示波器 (Scope)",
      kind: "scope",
      content: "",
      originalContent: "",
      eol: "\n",
      mtimeMs: null,
      dirty: false,
      model: null,
      viewState: null,
      changeDisposable: null,
    };
    state.openTabs.push(tab);
  }
  state.activeTabPath = SCOPE_TAB_PATH;
  renderEditorTabs();
  syncEditorView(null);
}

export function syncEditorView(jumpLine?: number | null): void {
  const host = $("monacoContainer");
  const diffHost = document.getElementById("monacoDiffContainer");
  const empty = $("editorEmptyState");
  const shell = document.querySelector<HTMLElement>(".editor-shell");
  const scopeWb = document.getElementById("scopeWorkbench");
  const monacoEditor = getMonacoEditor();
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (tab?.kind === "scope") {
    closeConflictDiffEditor();
    if (host) host.hidden = true;
    if (diffHost) diffHost.hidden = true;
    if (empty) empty.hidden = true;
    if (shell) shell.hidden = true;
    if (scopeWb) scopeWb.hidden = false;
    const bcIcon = $("breadcrumbIcon");
    if (bcIcon) bcIcon.hidden = true;
    $("breadcrumbPath").textContent = "原生示波器 · 快捷键: / 搜索 | Space 冻结 | R 复位 | A AutoY | D 动态Y | C 清空 | T 触发待机";
    $("editorDirtyHint").textContent = "";
    syncConflictBannerForActiveTab();
    window.__mcuOnScopeTabShown?.();
    return;
  }
  if (scopeWb) scopeWb.hidden = true;
  if (shell) shell.hidden = false;
  window.__mcuOnScopeTabHidden?.();
  if (!tab) {
    closeConflictDiffEditor();
    if (host) host.hidden = true;
    if (diffHost) diffHost.hidden = true;
    if (empty) empty.hidden = false;
    if (monacoEditor) monacoEditor.setModel(null);
    const bcIcon = $("breadcrumbIcon");
    if (bcIcon) bcIcon.hidden = true;
    $("breadcrumbPath").textContent = "打开左侧工程文件开始编辑与浏览";
    $("editorDirtyHint").textContent = "";
    syncEditorDecorations();
    syncConflictBannerForActiveTab();
    return;
  }
  if (empty) empty.hidden = true;
  if (tab.diffMode && tab.externalConflict && tab.model) {
    if (host) host.hidden = true;
    openConflictDiffEditor(tab);
  } else {
    closeConflictDiffEditor();
    if (host) host.hidden = false;
    if (monacoEditor && tab.model) {
      if (monacoEditor.getModel() !== tab.model) {
        monacoEditor.setModel(tab.model);
      }
      if (jumpLine && jumpLine > 0) jumpToLine(jumpLine);
      else if (tab.viewState) monacoEditor.restoreViewState(tab.viewState);
      syncEditorDecorations();
      monacoEditor.layout();
    }
  }
  const bcIcon = $("breadcrumbIcon");
  if (bcIcon) {
    const freshIcon = createFileIcon(tab.name);
    freshIcon.id = "breadcrumbIcon";
    freshIcon.hidden = false;
    bcIcon.replaceWith(freshIcon);
  }
  $("breadcrumbPath").textContent = displayPath(tab.path);
  $("editorDirtyHint").textContent = tab.externalConflict
    ? "外部修改冲突"
    : tab.externalDeleted
      ? "磁盘文件已删除"
      : tab.dirty
        ? "未保存 (Ctrl+S)"
        : "";
  syncConflictBannerForActiveTab();
}

export function renderEditorTabs(): void {
  const bar = $("editorTabs");
  const monacoEditor = getMonacoEditor();
  bar.replaceChildren();
  for (const t of state.openTabs) {
    const active = t.path === state.activeTabPath;
    const ext = t.name.split(".").pop()?.toLowerCase();
    const duplicate = state.openTabs.some((other) => other !== t && other.name === t.name);
    const tabClasses = [
      "editor-tab",
      t.externalConflict ? "tab-conflict" : "",
      t.externalDeleted ? "tab-deleted" : "",
    ].filter(Boolean).join(" ");
    const tabLabel = t.externalConflict
      ? `⚠ ${t.name}`
      : t.externalDeleted
        ? `${t.name} (已删除)`
        : t.dirty
          ? `● ${t.name}`
          : t.name;
    const item = el("div", {
      class: tabClasses,
      title: t.kind === "scope" ? "原生示波器（关闭标签不会中断后台录制）" : displayPath(t.path),
      role: "tab",
      "aria-selected": active ? "true" : "false",
      onclick: () => {
        if (state.activeTabPath !== t.path) {
          const cur = state.openTabs.find((x) => x.path === state.activeTabPath);
          if (cur && cur.kind !== "scope") {
            if (monacoEditor && !cur.diffMode && monacoEditor.getModel() === cur.model) {
              cur.viewState = monacoEditor.saveViewState();
            }
            pushNavHistory(cur.path, getCaretContext().lineNum);
          }
          state.activeTabPath = t.path;
          renderEditorTabs();
          syncEditorView(null);
          scheduleSaveWorkspaceMemory();
        }
      },
    }, [
      t.kind === "scope" ? el("span", { text: "📈", "aria-hidden": "true" }) : createFileIcon(t.name),
      el("span", { text: tabLabel }),
      duplicate && t.kind !== "scope" ? el("small", { text: displayPath(t.path).split(/[\\/]/).slice(-3, -1).join("/") }) : null,
      el("button", {
        type: "button",
        class: "tab-close",
        text: "×",
        "aria-label": `关闭 ${t.name}`,
        onclick: (e: Event) => {
          e.stopPropagation();
          if (t.kind !== "scope" && t.dirty && !window.confirm(`"${t.name}" 有未保存修改，确定关闭？`)) return;
          if (t.kind === "scope") window.__mcuOnScopeTabClosed?.();
          else disposeTabModel(t);
          state.openTabs = state.openTabs.filter((x) => x.path !== t.path);
          if (state.activeTabPath === t.path) {
            state.activeTabPath = state.openTabs.at(-1)?.path || null;
          }
          renderEditorTabs();
          syncEditorView(null);
          scheduleSaveWorkspaceMemory();
        },
      }),
    ]);
    bar.appendChild(item);
    if (active) item.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
}

export async function openEditorFile(
  filePath: string,
  jumpLine?: number | null,
  diagInfo?: any,
  recordHistory = true,
): Promise<void> {
  const reqKey = normalizePathKey(filePath);
  const monacoEditor = getMonacoEditor();
  const curTab = state.openTabs.find((t) => t.path === state.activeTabPath);
  const curLine = curTab ? getCaretContext().lineNum : 1;

  let tab = state.openTabs.find((t) => normalizePathKey(t.path) === reqKey);
  if (!tab) {
    const { status, json } = await api(`/api/project/file?path=${encodeURIComponent(filePath)}`);
    if (!json.ok) {
      const msg = json.error?.message || "denied";
      logEvent(`Cannot open file: ${msg}`, "error");
      if (status === 404 && json.error?.path) {
        const missingPath = json.error.path;
        showDiagBanner(`缺失文件: ${displayPath(missingPath)}`, true, "创建该文件", async () => {
          const { json: cJson } = await api("/api/project/file/create", {
            method: "POST",
            body: JSON.stringify({ path: missingPath }),
          });
          if (cJson.ok) {
            $("editorDiagBanner").hidden = true;
            logEvent(`Created missing file: ${displayPath(cJson.data.path)}`, "ok");
            await openEditorFile(cJson.data.path, 1, null, true);
            indexCppProject(true);
          } else {
            logEvent(`Create failed: ${cJson.error?.message || "error"}`, "error");
          }
        });
      } else {
        showDiagBanner(`无法打开文件: ${msg}`, false, null, null);
      }
      return;
    }
    const cleanPath = displayPath(json.data.path);
    if (json.data.lossy_utf8) {
      logEvent(`文件含非 UTF-8 字符，已按兼容模式只读解码显示: ${cleanPath}`, "info");
    }
    const canonKey = normalizePathKey(cleanPath);
    tab = state.openTabs.find((t) => normalizePathKey(t.path) === canonKey);
    if (!tab) {
      const name = cleanPath.split(/[\\/]/).pop() || cleanPath;
      const raw = json.data.content || "";
      const eol: "\r\n" | "\n" = raw.includes("\r\n") ? "\r\n" : "\n";
      const normalized = raw.replace(/\r\n/g, "\n");
      let model: any = null;
      if (window.monaco?.editor) {
        const uri = pathToMonacoUri(cleanPath);
        const existingModel = window.monaco.editor.getModel(uri);
        if (existingModel) {
          unmarkPreviewModel(uri.toString());
          if (existingModel.getValue() !== normalized) {
            setSyncingModel(true);
            existingModel.setValue(normalized);
            setSyncingModel(false);
          }
          model = existingModel;
        } else {
          model = window.monaco.editor.createModel(normalized, detectMonacoLanguage(name), uri);
        }
      }
      tab = {
        path: cleanPath,
        name,
        content: normalized,
        originalContent: normalized,
        eol,
        mtimeMs: json.data.mtime_ms ?? null,
        dirty: false,
        model,
        viewState: null,
        changeDisposable: null,
      };
      if (model) {
        const capturedTab = tab;
        tab.changeDisposable = model.onDidChangeContent(() => {
          if (isSyncingModelNow()) return;
          capturedTab.content = model.getValue();
          capturedTab.dirty = capturedTab.content !== capturedTab.originalContent;
          renderEditorTabs();
          $("editorDirtyHint").textContent = capturedTab.dirty ? "未保存 (Ctrl+S)" : "";
          lspClient.didChange(capturedTab);
        });
        applyDiagnosticsToTab(tab);
        lspClient.didOpen(tab);
      }
      state.openTabs.push(tab);
    }
  }

  if (curTab && monacoEditor && monacoEditor.getModel() === curTab.model) {
    curTab.viewState = monacoEditor.saveViewState();
  }

  if (recordHistory && curTab) {
    const targetKey = normalizePathKey(tab.path);
    const curKey = normalizePathKey(curTab.path);
    if (targetKey !== curKey || (jumpLine && jumpLine !== curLine)) {
      pushNavHistory(curTab.path, curLine);
    }
  }

  state.activeTabPath = tab.path;
  renderEditorTabs();
  syncEditorView(jumpLine);
  scheduleSaveWorkspaceMemory();
  if (diagInfo) {
    showDiagBanner(
      `Line ${diagInfo.line || "?"}: [${diagInfo.severity}] ${diagInfo.message}`,
      diagInfo.severity === "warning",
      null,
      null,
    );
  } else {
    $("editorDiagBanner").hidden = true;
  }
}

export async function triggerGotoDefinition(overrideCtx?: { lineNum?: number; lineText?: string; symbol?: string }): Promise<void> {
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  const projPath = state.project?.project_path;
  if (!tab || !projPath) return;
  const ctx = overrideCtx && typeof overrideCtx.lineText === "string" ? overrideCtx : getCaretContext();
  const { lineNum, lineText, symbol } = ctx;
  if (!symbol && !(lineText || "").includes("#include")) return;
  if (!state.langIndexed) {
    await indexCppProject(false);
  }

  const { json } = await api("/api/lang/goto", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target: state.activeTarget?.name || undefined,
      file: tab.path,
      line: lineNum,
      symbol: symbol || undefined,
      line_text: lineText,
    }),
  });
  if (!json.ok || !json.data?.matches?.length) {
    $("editorDirtyHint").textContent = symbol ? `未找到定义: ${symbol}` : "未找到头文件";
    logEvent(`Go-to-definition: no match for '${symbol || (lineText || "").trim()}'`);
    return;
  }
  const target = json.data.matches[0];
  await openEditorFile(target.file, target.line || 1, null, true);
  if (json.data.matches.length > 1) {
    $("editorDirtyHint").textContent = `已跳转 (${json.data.matches.length} 处匹配)`;
  }
}

export async function navHistory(dir: number): Promise<void> {
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  const curLine = tab ? getCaretContext().lineNum : 1;
  if (dir < 0 && state.navBack.length) {
    const dest = state.navBack.pop()!;
    if (tab) state.navForward.push({ path: tab.path, line: curLine });
    updateNavButtons();
    await openEditorFile(dest.path, dest.line, null, false);
  } else if (dir > 0 && state.navForward.length) {
    const dest = state.navForward.pop()!;
    if (tab) state.navBack.push({ path: tab.path, line: curLine });
    updateNavButtons();
    await openEditorFile(dest.path, dest.line, null, false);
  }
}

export async function saveTab(tab: any, force = false): Promise<boolean> {
  if (!tab || tab.kind === "scope") return false;
  const savedContent = tab.content;
  const diskContent = tab.eol === "\r\n" ? savedContent.replace(/\n/g, "\r\n") : savedContent;
  markTabSaving(tab.path);
  try {
    let { status, json } = await api("/api/project/file/save", {
      method: "POST",
      body: JSON.stringify({
        path: tab.path,
        content: diskContent,
        expected_mtime_ms: tab.mtimeMs ?? undefined,
        force,
      }),
    });
    if (status === 404 && tab.externalDeleted) {
      const recreated = await api("/api/project/file/create", {
        method: "POST",
        body: JSON.stringify({
          path: tab.path,
          content: diskContent,
        }),
      });
      status = recreated.status;
      json = recreated.json;
    }
    if (status === 409 && json.error?.code === "EXTERNAL_MODIFIED") {
      await enterExternalConflict(tab, true);
      return false;
    }
    if (!json.ok) {
      logEvent(`Save failed: ${json.error?.message || "error"}`, "error");
      return false;
    }
    tab.originalContent = savedContent;
    tab.mtimeMs = json.data.mtime_ms ?? tab.mtimeMs;
    tab.dirty = tab.content !== savedContent;
    tab.externalConflict = null;
    tab.externalDeleted = false;
    tab.diffMode = false;
    closeConflictDiffEditor();
    if (state.activeTabPath === tab.path) {
      syncEditorView(null);
    }
    lspClient.didSave(tab);
    logEvent(`Saved ${tab.name} (${json.data.bytes}B)`, "ok");
    return true;
  } finally {
    unmarkTabSaving(tab.path);
  }
}

export async function saveActiveFile(): Promise<void> {
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (!tab) return;
  if (await saveTab(tab)) {
    renderEditorTabs();
    $("editorDirtyHint").textContent = tab.dirty ? "未保存 (Ctrl+S)" : "已保存";
  }
}

export async function saveAllDirtyTabs(
  filter?: (tab: OpenTab) => boolean,
): Promise<{ savedNames: string[]; failedNames: string[] }> {
  const dirtyTabs = state.openTabs.filter((t) => t.dirty && (!filter || filter(t)));
  const savedNames: string[] = [];
  const failedNames: string[] = [];
  let firstConflictTab: OpenTab | null = null;
  for (const t of dirtyTabs) {
    if (await saveTab(t)) {
      savedNames.push(t.name);
    } else {
      failedNames.push(t.name);
      if (!firstConflictTab && (t.externalConflict || t.externalDeleted)) {
        firstConflictTab = t;
      }
    }
  }
  if (firstConflictTab) {
    const active = state.openTabs.find((t) => t.path === state.activeTabPath);
    if (!active?.externalConflict && !active?.externalDeleted) {
      state.activeTabPath = firstConflictTab.path;
    }
    renderEditorTabs();
    syncEditorView(null);
  } else if (dirtyTabs.length) {
    renderEditorTabs();
    if (state.activeTabPath) {
      const cur = state.openTabs.find((t) => t.path === state.activeTabPath);
      $("editorDirtyHint").textContent = cur?.dirty ? "未保存 (Ctrl+S)" : "已保存";
    }
  }
  return { savedNames, failedNames };
}

export async function saveAllDirtyFilesCommand(): Promise<void> {
  const dirty = state.openTabs.filter((t) => t.kind !== "scope" && t.dirty);
  if (dirty.length === 0) {
    $("editorDirtyHint").textContent = "无未保存更改";
    return;
  }
  const { savedNames, failedNames } = await saveAllDirtyTabs((t) => t.kind !== "scope");
  if (failedNames.length > 0) {
    $("editorDirtyHint").textContent = "存在外部修改冲突或保存失败";
    logEvent(`部分文件未保存或存在外部修改冲突: ${failedNames.join(", ")}`, "error");
  } else {
    $("editorDirtyHint").textContent = savedNames.length > 1 ? `已保存 ${savedNames.length} 个文件` : "已保存";
  }
}

export function promptGoToLine(): void {
  if (!state.activeTabPath) return;
  const raw = window.prompt("跳转到行号 (1..N):", "1");
  if (!raw) return;
  const n = Number(raw);
  if (Number.isInteger(n) && n > 0) jumpToLine(n);
}

export function closeActiveTab(): void {
  const cur = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (!cur) return;
  if (cur.kind !== "scope" && cur.dirty && !window.confirm(`"${cur.name}" 有未保存修改，确定关闭？`)) return;
  if (cur.kind === "scope") window.__mcuOnScopeTabClosed?.();
  else disposeTabModel(cur);
  state.openTabs = state.openTabs.filter((x) => x.path !== cur.path);
  state.activeTabPath = state.openTabs.at(-1)?.path || null;
  renderEditorTabs();
  syncEditorView(null);
  scheduleSaveWorkspaceMemory();
}

export function closeAllTabs(): void {
  if (state.openTabs.some((t) => t.kind !== "scope" && t.dirty) && !window.confirm("有未保存文件，确定全部关闭？")) return;
  state.openTabs.forEach((t) => {
    if (t.kind === "scope") window.__mcuOnScopeTabClosed?.();
    else disposeTabModel(t);
  });
  state.openTabs = [];
  state.activeTabPath = null;
  renderEditorTabs();
  syncEditorView(null);
  scheduleSaveWorkspaceMemory();
}
