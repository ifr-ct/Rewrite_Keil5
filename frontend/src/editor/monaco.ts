import { $, api, displayPath, el, logEvent, normalizePathKey, saveBreakpointsToStorage, state } from "../core/state";
import { getSavedConfigForSource, openBreakpointsDialog, removeLocalConfigForSource } from "../debug/breakpointsDialog";
import type { OpenTab } from "../core/types";
import { commandRegistry } from "../commands/registry";
import { FALLBACK_CPP_KEYWORDS, lspClient, lspLocationsToMonaco, lspRangeToMonaco, mapLspCompletionKind } from "./lsp";
import { openEditorFile } from "./tabs";
import { indexCppProject } from "../project/project";

let monacoEditor: any = null;
let monacoDecorations: any = null;
let monacoDiffEditor: any = null;
let diffOriginalModel: any = null;
let diffActiveTabPath: string | null = null;
let isSyncingModel = false;
let lastHwBreakpoints: number[] = [];
let debugContextKey: any = null;
let debugModeActive = false;

export function setMonacoDebugContext(active: boolean): void {
  debugModeActive = Boolean(active);
  debugContextKey?.set(debugModeActive);
}

export function getSelectedVariableExpression(): string | null {
  if (!monacoEditor) return null;
  const model = monacoEditor.getModel();
  const sel = monacoEditor.getSelection();
  if (!model || !sel || sel.isEmpty()) return null;
  const raw = (model.getValueInRange(sel) || "").trim();
  if (!raw || /[\r\n]/.test(raw)) return null;
  return raw;
}

export function getSelectedExpressionForScope(): string | null {
  if (!monacoEditor) return null;
  const model = monacoEditor.getModel();
  const sel = monacoEditor.getSelection();
  if (!model || !sel) return null;
  if (!sel.isEmpty()) {
    const raw = (model.getValueInRange(sel) || "").trim();
    if (raw && !/[\r\n]/.test(raw)) return raw;
  }
  const pos = monacoEditor.getPosition();
  if (!pos) return null;
  const line = model.getLineContent(pos.lineNumber) || "";
  const col = pos.column - 1;
  const isIdentChar = (c: string) => /[A-Za-z0-9_.\[\]]/.test(c);
  let l = col;
  let r = col;
  while (l > 0 && isIdentChar(line[l - 1])) l--;
  while (r < line.length && isIdentChar(line[r])) r++;
  const expr = line.slice(l, r).replace(/^\.+|\.+$/g, "").trim();
  return expr || null;
}
const MAX_PREVIEW_MODELS = 24;
const previewModelQueue: string[] = [];

export function unmarkPreviewModel(uriStr: string): void {
  const idx = previewModelQueue.indexOf(uriStr);
  if (idx !== -1) previewModelQueue.splice(idx, 1);
}

async function ensurePreviewModel(filePath: string, uri: any): Promise<any> {
  if (!window.monaco?.editor || !uri) return null;
  const existing = window.monaco.editor.getModel(uri);
  if (existing) return existing;
  try {
    const { json } = await api(`/api/project/file?path=${encodeURIComponent(filePath)}`);
    if (!json.ok) return null;
    // Re-check in case another concurrent hover/open created the model while awaiting.
    const raced = window.monaco.editor.getModel(uri);
    if (raced) return raced;
    const cleanPath = displayPath(json.data?.path || filePath);
    const name = cleanPath.split(/[\\/]/).pop() || cleanPath;
    const normalized = (json.data?.content || "").replace(/\r\n/g, "\n");
    const model = window.monaco.editor.createModel(normalized, detectMonacoLanguage(name), uri);
    const uriStr = uri.toString();
    previewModelQueue.push(uriStr);
    while (previewModelQueue.length > MAX_PREVIEW_MODELS) {
      const oldestStr = previewModelQueue.shift()!;
      const oldUri = window.monaco.Uri.parse(oldestStr);
      const isOpenTab = state.openTabs.some(
        (t) => t.model && t.model.uri.toString() === oldestStr,
      );
      if (!isOpenTab) {
        const oldModel = window.monaco.editor.getModel(oldUri);
        if (oldModel) oldModel.dispose();
      }
    }
    return model;
  } catch {
    return null;
  }
}

export function getMonacoEditor(): any {
  return monacoEditor;
}

export function setSyncingModel(v: boolean): void {
  isSyncingModel = v;
}

export function isSyncingModelNow(): boolean {
  return isSyncingModel;
}

export function getMonacoTheme(): string {
  const explicit = document.documentElement.getAttribute("data-theme");
  if (explicit === "light") return "vs";
  if (explicit === "dark") return "vs-dark";
  return window.matchMedia?.("(prefers-color-scheme: light)").matches ? "vs" : "vs-dark";
}

export function syncMonacoTheme(): void {
  if (window.monaco?.editor) {
    window.monaco.editor.setTheme(getMonacoTheme());
  }
}

export function detectMonacoLanguage(name: string): string {
  const lower = (name || "").toLowerCase();
  if (/\.(c|h)$/.test(lower)) return "c";
  if (/\.(cpp|cc|cxx|hpp|hh|hxx)$/.test(lower)) return "cpp";
  if (/\.(s|asm|inc)$/.test(lower)) return "arm-asm";
  if (/\.(json|jsonc)$/.test(lower)) return "json";
  if (/\.(xml|uvprojx|uvoptx|uvmpw|svd|pdsc|gpdsc)$/.test(lower)) return "xml";
  if (/\.(md|markdown)$/.test(lower)) return "markdown";
  if (/\.(yml|yaml)$/.test(lower)) return "yaml";
  if (/\.ps1$/.test(lower)) return "powershell";
  if (/\.(sh|bash)$/.test(lower)) return "shell";
  if (/\.py$/.test(lower)) return "python";
  if (/\.rs$/.test(lower)) return "rust";
  if (/\.(ini|toml|sct|cfg|conf)$/.test(lower)) return "ini";
  return "plaintext";
}

export function pathToMonacoUri(cleanPath: string): any {
  return window.monaco.Uri.file(displayPath(cleanPath).replace(/\\/g, "/"));
}

export function monacoUriToPath(uri: any): string {
  if (!uri) return "";
  const p = uri.path || "";
  return p.replace(/^\/([a-zA-Z]:)/, "$1").replace(/\//g, "\\");
}

function resolveDiagFileKey(diagFile: string): string {
  if (!diagFile) return "";
  const isAbs = /^[a-zA-Z]:[\\/]/.test(diagFile) || diagFile.startsWith("\\\\");
  const full = !isAbs && state.project?.base_dir
    ? `${state.project.base_dir}\\${diagFile}`
    : diagFile;
  return normalizePathKey(full);
}

export function applyDiagnosticsToTab(tab: OpenTab): void {
  if (!tab?.model || !window.monaco?.editor) return;
  const tabKey = normalizePathKey(tab.path);
  const maxLine = tab.model.getLineCount();
  const markers: any[] = [];
  for (const d of state.lastDiagnostics || []) {
    if (!d?.file) continue;
    if (resolveDiagFileKey(d.file) !== tabKey) continue;
    const line = Math.max(1, Math.min(d.line || 1, maxLine));
    const lineText = tab.model.getLineContent(line) || "";
    const startCol = Math.max(1, Math.min(d.column || 1, Math.max(1, lineText.length + 1)));
    const endCol = Math.max(startCol + 1, lineText.length + 1);
    const severity = d.severity === "error"
      ? window.monaco.MarkerSeverity.Error
      : d.severity === "warning"
        ? window.monaco.MarkerSeverity.Warning
        : window.monaco.MarkerSeverity.Info;
    markers.push({
      severity,
      message: d.message || "",
      startLineNumber: line,
      startColumn: startCol,
      endLineNumber: line,
      endColumn: endCol,
      source: "mcu-build",
    });
  }
  window.monaco.editor.setModelMarkers(tab.model, "mcu-build", markers);
}

export function applyDiagnosticsToAllModels(): void {
  for (const tab of state.openTabs) applyDiagnosticsToTab(tab);
}

export function syncEditorDecorations(): void {
  if (!monacoEditor || !monacoDecorations || !window.monaco) return;
  const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
  if (!tab?.model) {
    monacoDecorations.set([]);
    return;
  }
  const maxLine = tab.model.getLineCount();
  const key = normalizePathKey(tab.path);
  const bpSet = state.sourceBreakpoints.get(key);
  const decs: any[] = [];
  if (bpSet) {
    for (const ln of bpSet) {
      if (ln < 1 || ln > maxLine) continue;
      const base = (tab.path.split(/[\\/]/).pop() || "").toLowerCase();
      const bound = (state.boundBreakpoints || []).find((b) => {
        if (b.kind === "watchpoint") return false;
        const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
        return bf === base && (b.line === ln || b.requested_line === ln);
      });
      const savedCfg = getSavedConfigForSource(tab.path, ln);
      const failed = Boolean(bound && (bound.last_error || (bound.enabled === false && !savedCfg?.enabled)));
      const disabled = bound ? bound.enabled === false && !failed : savedCfg ? !savedCfg.enabled : false;
      const cond = bound?.condition || savedCfg?.condition || null;
      const cnt = bound?.hit_count_target ?? savedCfg?.hit_count_target ?? 1;
      const cmd = bound?.command || savedCfg?.command || null;
      const isCond = Boolean(cond || cnt > 1 || cmd);
      const extraParts: string[] = [];
      if (cond) extraParts.push(`if: ${cond}`);
      if (cnt > 1) extraParts.push(`Count: ${bound?.hit_count || 0}/${cnt}`);
      if (cmd) extraParts.push(`Log: ${cmd}`);
      if (bound?.total_hits) extraParts.push(`Hits: ${bound.total_hits}`);
      const extra = extraParts.length ? `\n${extraParts.join(" · ")}` : "";
      const hover = failed
        ? `断点错误 (Line ${ln}) @ 0x${bound!.address.toString(16).padStart(8, "0")} — ${bound!.last_error || "恢复失败"}${extra}`
        : disabled
          ? `已禁用断点 (Line ${ln})${extra}`
          : bound
            ? `${isCond ? "条件断点" : "源码断点"} (Line ${ln}) @ 0x${bound.address.toString(16).padStart(8, "0")}${extra}`
            : `${isCond ? "条件断点" : "断点"} (Line ${ln})${extra}`;
      const glyphClass = failed
        ? "monaco-bp-glyph monaco-bp-glyph-failed"
        : disabled
          ? "monaco-bp-glyph monaco-bp-glyph-disabled"
          : isCond
            ? "monaco-bp-glyph monaco-bp-glyph-cond"
            : "monaco-bp-glyph";
      decs.push({
        range: new window.monaco.Range(ln, 1, ln, 1),
        options: {
          isWholeLine: true,
          glyphMarginClassName: glyphClass,
          className: "monaco-bp-line",
          glyphMarginHoverMessage: { value: hover },
        },
      });
    }
  }
  if (state.haltedPcLocation && normalizePathKey(state.haltedPcLocation.path) === key) {
    const pcLine = Math.max(1, Math.min(state.haltedPcLocation.line || 1, maxLine));
    decs.push({
      range: new window.monaco.Range(pcLine, 1, pcLine, 1),
      options: {
        isWholeLine: true,
        glyphMarginClassName: "monaco-pc-glyph",
        className: "monaco-pc-line",
        glyphMarginHoverMessage: { value: `当前停核 PC (Line ${pcLine})` },
      },
    });
  }
  monacoDecorations.set(decs);
}

export function toggleSourceBreakpoint(filePath: string | null, lineNum: number): void {
  if (!filePath || !lineNum || lineNum < 1) return;
  const key = normalizePathKey(filePath);
  let set = state.sourceBreakpoints.get(key);
  if (!set) {
    set = new Set();
    state.sourceBreakpoints.set(key, set);
  }
  const adding = !set.has(lineNum);
  if (adding) set.add(lineNum);
  else {
    set.delete(lineNum);
    removeLocalConfigForSource(filePath, lineNum);
  }
  if (!set.size) state.sourceBreakpoints.delete(key);
  saveBreakpointsToStorage();
  syncEditorDecorations();
  renderBreakpointsList();

  // If a debug session is active, bind/clear the hardware breakpoint via DWARF .debug_line
  if (state.activeSession) {
    api("/api/debug/breakpoint", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession?.session_id,
        action: adding ? "set" : "clear",
        file: filePath,
        line: lineNum,
      }),
    }).then(({ json }) => {
      if (!json.ok) {
        logEvent(`Source BP ${adding ? "set" : "clear"} failed (${lineNum}): ${json.error?.message || "no line mapping"}`, "error");
        return;
      }
      const details = json.data?.breakpoint_details || [];
      state.boundBreakpoints = details;
      // Snap gutter marker if DWARF mapped requested_line to a nearby executable line
      if (adding) {
        const base = (filePath.split(/[\\/]/).pop() || "").toLowerCase();
        const snapped = details.find((b: any) => {
          const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
          return bf === base && b.requested_line === lineNum && b.line && b.line !== lineNum;
        });
        if (snapped) {
          const s = state.sourceBreakpoints.get(key);
          if (s) {
            s.delete(lineNum);
            s.add(snapped.line);
            saveBreakpointsToStorage();
          }
          logEvent(`BP snapped from line ${lineNum} → ${snapped.line} (0x${snapped.address.toString(16).padStart(8, "0")})`, "info");
        }
      }
      syncEditorDecorations();
      renderBreakpointsList(json.data?.breakpoints || [], details);
      window.__mcuOnBreakpointChanged?.();
    });
  } else {
    window.__mcuOnBreakpointChanged?.();
  }
}

export function renderBreakpointsList(hwBreakpoints?: number[], details?: any[]): void {
  if (Array.isArray(hwBreakpoints)) lastHwBreakpoints = hwBreakpoints;
  if (Array.isArray(details)) state.boundBreakpoints = details;
  const bpList = $("bpList");
  if (!bpList) return;
  bpList.replaceChildren();

  const bpBadge = $("bpCountBadge");
  if (bpBadge) {
    let sourceCount = 0;
    for (const s of state.sourceBreakpoints.values()) sourceCount += s.size;
    const wpCount = (state.boundBreakpoints || []).filter((b) => b.kind === "watchpoint").length
      || (state.breakpointConfigs || []).filter((c) => c.kind === "watchpoint").length;
    bpBadge.textContent = String(Math.max(lastHwBreakpoints.length + wpCount, sourceCount + wpCount));
  }

  const shownAddrs = new Set<number>();
  for (const [key, set] of state.sourceBreakpoints.entries()) {
    const openTab = state.openTabs.find((t) => normalizePathKey(t.path) === key);
    const fullPath = openTab?.path || key;
    const baseName = fullPath.split(/[\\/]/).pop() || fullPath;
    for (const ln of Array.from(set).sort((a, b) => a - b)) {
      const bound = (state.boundBreakpoints || []).find((b) => {
        if (b.kind === "watchpoint") return false;
        const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
        return bf === baseName.toLowerCase() && (b.line === ln || b.requested_line === ln);
      });
      const savedCfg = getSavedConfigForSource(fullPath, ln);
      if (bound) shownAddrs.add(bound.address);
      const failed = Boolean(bound && bound.last_error);
      const enabled = bound ? bound.enabled !== false : savedCfg ? savedCfg.enabled : true;
      const cond = bound?.condition || savedCfg?.condition || null;
      const cnt = bound?.hit_count_target ?? savedCfg?.hit_count_target ?? 1;
      const suffix = `${cond ? ` [if ${cond}]` : ""}${cnt > 1 ? ` [×${cnt}]` : ""}`;
      const label = failed
        ? `⚠ ${baseName}:${ln}${suffix} (${bound!.last_error})`
        : bound
          ? `${enabled ? "●" : "○"} ${baseName}:${ln} @ 0x${bound.address.toString(16).padStart(8, "0")}${suffix}`
          : `○ ${baseName}:${ln}${suffix} (待同步)`;
      bpList.appendChild(el("div", { class: "section-row" }, [
        el("button", {
          type: "button",
          class: `btn btn-xs mono ${failed ? "bp-badge-failed" : bound ? "bp-badge-bound" : "bp-badge-pending"}`,
          style: "border:none;background:transparent;padding:0;text-align:left;cursor:pointer;overflow:hidden;text-overflow:ellipsis;white-space:nowrap",
          text: label,
          onclick: () => openEditorFile(fullPath, ln, null, true),
        }),
        el("span", { style: "display:flex;gap:2px;flex-shrink:0" }, [
          el("button", {
            type: "button",
            class: "btn btn-xs",
            title: "编辑条件断点",
            text: "✎",
            onclick: () => openBreakpointsDialog({
              expression: `${fullPath}:${ln}`,
              condition: cond || "",
              count: cnt,
              command: bound?.command || savedCfg?.command || "",
              editId: bound?.id,
            }),
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "×",
            onclick: () => toggleSourceBreakpoint(fullPath, ln),
          }),
        ]),
      ]));
    }
  }

  for (const bp of state.boundBreakpoints || []) {
    if (bp.kind !== "watchpoint") continue;
    const acc = bp.access === "read" ? "R" : bp.access === "read_write" ? "RW" : "W";
    const condSuffix = bp.condition ? ` [if ${bp.condition}]` : "";
    bpList.appendChild(el("div", { class: "section-row" }, [
      el("span", {
        class: bp.last_error ? "bp-badge-failed" : bp.enabled === false ? "muted" : "bp-badge-bound",
        style: "overflow:hidden;text-overflow:ellipsis;white-space:nowrap",
        text: `${bp.enabled === false ? "○" : "◆"} ${bp.expression || `0x${bp.address.toString(16)}`} [${acc} ${bp.size || 4}B${bp.watchpoint_mode === "hw_value" || bp.hw_match_value != null ? " · HW" : bp.watchpoint_mode === "sw_poll" ? " · SW-Poll" : bp.condition ? " · SW" : ""}]${condSuffix}`,
        title: bp.watchpoint_mode === "hw_value" || bp.hw_match_value != null
          ? "DWT 硬件数据值匹配已启用（零停核全速运行）"
          : bp.watchpoint_mode === "sw_poll"
            ? "检测到高频写入，已自动切换为零停核高速监测（接近目标值时自动重装 DWT 精确捕获）"
            : bp.condition
              ? "当前芯片不支持 DWT DATAVMATCH 或条件非简单相等，已启用软件条件评估"
              : undefined,
      }),
      el("span", { style: "display:flex;gap:2px;flex-shrink:0" }, [
        el("button", {
          type: "button",
          class: "btn btn-xs",
          title: "编辑数据断点",
          text: "✎",
          onclick: () => openBreakpointsDialog({
            expression: bp.expression || `0x${bp.address.toString(16).padStart(8, "0")}`,
            condition: bp.condition || "",
            count: bp.hit_count_target || 1,
            command: bp.command || "",
            access: bp.access || "write",
            size: bp.size || 4,
            editId: bp.id,
          }),
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "×",
          onclick: async () => {
            const { json } = await api("/api/debug/breakpoint", {
              method: "POST",
              body: JSON.stringify({
                session_id: state.activeSession?.session_id,
                action: "clear",
                id: bp.id,
              }),
            });
            if (json.ok) renderBreakpointsList(json.data?.breakpoints || [], json.data?.breakpoint_details || []);
          },
        }),
      ]),
    ]));
  }

  for (const bp of lastHwBreakpoints) {
    if (shownAddrs.has(bp)) continue;
    const detail = (state.boundBreakpoints || []).find((b) => b.address === bp);
    const failed = Boolean(detail && detail.enabled === false);
    const loc = detail?.file && detail?.line
      ? ` (${detail.file.split(/[\\/]/).pop()}:${detail.line})`
      : detail?.symbol
        ? ` (${detail.symbol})`
        : "";
    bpList.appendChild(el("div", { class: "section-row" }, [
      el("span", {
        class: failed ? "bp-badge-failed" : "bp-badge-bound",
        text: failed
          ? `⚠ 0x${bp.toString(16).padStart(8, "0")}${loc} (恢复失败)`
          : `● 0x${bp.toString(16).padStart(8, "0")}${loc}`,
      }),
      el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "×",
        onclick: async () => {
          const { json } = await api("/api/debug/breakpoint", {
            method: "POST",
            body: JSON.stringify({
              session_id: state.activeSession?.session_id,
              action: "clear",
              address: bp,
            }),
          });
          if (json.ok) renderBreakpointsList(json.data?.breakpoints || [], json.data?.breakpoint_details || []);
        },
      }),
    ]));
  }
}

export function closeConflictDiffEditor(): void {
  if (monacoDiffEditor) {
    monacoDiffEditor.setModel(null);
  }
  if (diffOriginalModel) {
    diffOriginalModel.dispose();
    diffOriginalModel = null;
  }
  diffActiveTabPath = null;
  const host = document.getElementById("monacoDiffContainer");
  if (host) host.hidden = true;
}

export function openConflictDiffEditor(tab: OpenTab): void {
  const host = document.getElementById("monacoDiffContainer");
  if (!host || !window.monaco?.editor || !tab.model || !tab.externalConflict) return;
  const M = window.monaco;
  if (!monacoDiffEditor) {
    monacoDiffEditor = M.editor.createDiffEditor(host, {
      theme: getMonacoTheme(),
      automaticLayout: true,
      renderSideBySide: true,
      originalEditable: false,
      readOnly: false,
      minimap: { enabled: false },
      fontSize: 13,
      fontFamily: "var(--font-mono)",
      scrollBeyondLastLine: false,
    });
    const modifiedEditor = monacoDiffEditor.getModifiedEditor();
    modifiedEditor?.addCommand?.(M.KeyMod.CtrlCmd | M.KeyCode.KeyS, () => commandRegistry.execute("file.save"));
  }
  monacoDiffEditor.setModel(null);
  if (diffOriginalModel) {
    diffOriginalModel.dispose();
    diffOriginalModel = null;
  }
  diffOriginalModel = M.editor.createModel(
    tab.externalConflict.diskContent,
    detectMonacoLanguage(tab.name),
  );
  monacoDiffEditor.setModel({
    original: diffOriginalModel,
    modified: tab.model,
  });
  diffActiveTabPath = tab.path;
  host.hidden = false;
  monacoDiffEditor.layout();
}

export function disposeTabModel(tab: OpenTab | null | undefined): void {
  if (!tab) return;
  if (diffActiveTabPath === tab.path) {
    closeConflictDiffEditor();
  }
  lspClient.didClose(tab);
  if (tab.changeDisposable) {
    tab.changeDisposable.dispose();
    tab.changeDisposable = null;
  }
  if (tab.model) {
    if (window.monaco?.editor) {
      window.monaco.editor.setModelMarkers(tab.model, "mcu-build", []);
      window.monaco.editor.setModelMarkers(tab.model, "clangd-lsp", []);
    }
    tab.model.dispose();
    tab.model = null;
  }
}

export function initMonacoEditor(): void {
  const host = $("monacoContainer");
  if (!host || !window.monaco?.editor) {
    logEvent("Monaco Editor bundle failed to load.", "error");
    return;
  }
  const M = window.monaco;
  monacoEditor = M.editor.create(host, {
    model: null,
    theme: getMonacoTheme(),
    automaticLayout: true,
    glyphMargin: true,
    folding: true,
    showFoldingControls: "mouseover",
    minimap: { enabled: true },
    multiCursorModifier: "alt",
    scrollBeyondLastLine: false,
    fontSize: 13,
    tabSize: 2,
    insertSpaces: true,
    bracketPairColorization: { enabled: true },
    fixedOverflowWidgets: true,
    renderWhitespace: "selection",
    wordWrap: "off",
  });
  monacoDecorations = monacoEditor.createDecorationsCollection([]);
  debugContextKey = monacoEditor.createContextKey("mcuDebugActive", debugModeActive);

  monacoEditor.onDidChangeCursorPosition((e: any) => {
    $("cursorStatus").textContent = `Ln ${e.position.lineNumber}, Col ${e.position.column}`;
  });

  monacoEditor.onMouseDown((e: any) => {
    if (e.target.type === M.editor.MouseTargetType.GUTTER_GLYPH_MARGIN && e.target.position) {
      if (e.event?.rightButton) {
        e.event.preventDefault();
        const ln = e.target.position.lineNumber;
        if (state.activeTabPath) {
          const base = (state.activeTabPath.split(/[\\/]/).pop() || "").toLowerCase();
          const bound = (state.boundBreakpoints || []).find((b) => {
            if (b.kind === "watchpoint") return false;
            const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
            return bf === base && (b.line === ln || b.requested_line === ln);
          });
          const saved = getSavedConfigForSource(state.activeTabPath, ln);
          openBreakpointsDialog({
            expression: `${state.activeTabPath}:${ln}`,
            condition: bound?.condition || saved?.condition || "",
            count: bound?.hit_count_target ?? saved?.hit_count_target ?? 1,
            command: bound?.command || saved?.command || "",
            editId: bound?.id,
          });
        }
        return;
      }
      toggleSourceBreakpoint(state.activeTabPath, e.target.position.lineNumber);
    }
  });

  M.languages.registerDefinitionProvider(["c", "cpp"], {
    provideDefinition: async (model: any, position: any) => {
      const lineText = model.getLineContent(position.lineNumber) || "";
      const word = model.getWordAtPosition(position);
      let originRange: any = word
        ? new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn)
        : undefined;
      const incM = /^\s*#\s*include\s*([<"])([^>"]+)([>"])/.exec(lineText);
      if (incM) {
        const specStart = lineText.indexOf(incM[2], incM.index) + 1;
        const specEnd = specStart + incM[2].length;
        if (position.column >= specStart - 1 && position.column <= specEnd + 1) {
          originRange = new M.Range(position.lineNumber, specStart, position.lineNumber, specEnd);
        }
      }

      const enrichLocations = async (locs: any[]) => {
        if (!locs.length) return null;
        const first = locs[0];
        const firstPath = monacoUriToPath(first.uri);
        const targetModel = firstPath ? await ensurePreviewModel(firstPath, first.uri) : null;
        return locs.map((loc, idx) => {
          let range = loc.range;
          if (idx === 0 && targetModel) {
            const line = Math.max(1, Math.min(range.startLineNumber || 1, targetModel.getLineCount()));
            const endLine = Math.max(line, Math.min(range.endLineNumber || line, targetModel.getLineCount()));
            const endCol = range.startLineNumber === range.endLineNumber && range.startColumn === range.endColumn
              ? targetModel.getLineMaxColumn(line)
              : range.endColumn;
            range = new M.Range(line, Math.max(1, range.startColumn || 1), endLine, Math.max(2, endCol));
          }
          return {
            uri: loc.uri,
            range,
            originSelectionRange: originRange,
            targetSelectionRange: range,
          };
        });
      };

      if (lspClient.ready) {
        try {
          const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
          const res = await lspClient.request("textDocument/definition", {
            textDocument: { uri },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
          });
          const locs = lspLocationsToMonaco(M, res);
          if (locs.length) return enrichLocations(locs);
        } catch { /* fall back to cpp_index */ }
      }
      const projPath = state.project?.project_path;
      if (!projPath) return null;
      if (!state.langIndexed) await indexCppProject(false);
      const symbol = word?.word || "";
      if (!symbol && !lineText.includes("#include")) return null;
      const filePath = monacoUriToPath(model.uri);
      const { json } = await api("/api/lang/goto", {
        method: "POST",
        body: JSON.stringify({
          project_path: projPath,
          target: state.activeTarget?.name || undefined,
          file: filePath,
          line: position.lineNumber,
          symbol: symbol || undefined,
          line_text: lineText,
        }),
      });
      if (!json.ok || !json.data?.matches?.length) return null;
      const locs = json.data.matches.map((m: any) => {
        const line = Math.max(1, m.line || 1);
        return {
          uri: pathToMonacoUri(m.file),
          range: new M.Range(line, 1, line, 1),
        };
      });
      return enrichLocations(locs);
    },
  });

  M.languages.registerCompletionItemProvider(["c", "cpp"], {
    triggerCharacters: [".", ">", ":", "#"],
    provideCompletionItems: async (model: any, position: any) => {
      const word = model.getWordUntilPosition(position);
      const defaultRange = new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
      if (lspClient.ready) {
        try {
          const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
          const res = await lspClient.request("textDocument/completion", {
            textDocument: { uri },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
          });
          const items = Array.isArray(res) ? res : (res?.items || []);
          return {
            suggestions: items.map((it: any) => ({
              label: it.label,
              kind: mapLspCompletionKind(M, it.kind),
              detail: it.detail || undefined,
              documentation: typeof it.documentation === "string"
                ? it.documentation
                : it.documentation?.value,
              insertText: it.textEdit?.newText || it.insertText || it.label,
              range: it.textEdit?.range ? lspRangeToMonaco(M, it.textEdit.range) : defaultRange,
              sortText: it.sortText || undefined,
            })),
          };
        } catch { /* fall back to symbols + keywords */ }
      }
      const suggestions: any[] = [];
      for (const kw of FALLBACK_CPP_KEYWORDS) {
        suggestions.push({
          label: kw,
          kind: M.languages.CompletionItemKind.Keyword,
          insertText: kw,
          range: defaultRange,
        });
      }
      for (const sym of state.symbolsCache || []) {
        if (!sym?.name) continue;
        const addr = sym.address !== null && sym.address !== undefined
          ? ` @ 0x${sym.address.toString(16)}`
          : "";
        suggestions.push({
          label: sym.name,
          kind: M.languages.CompletionItemKind.Variable,
          detail: `${sym.scalar_type || "symbol"}${addr}`,
          insertText: sym.name,
          range: defaultRange,
        });
      }
      return { suggestions };
    },
  });

  M.languages.registerHoverProvider(["c", "cpp"], {
    provideHover: async (model: any, position: any) => {
      if (lspClient.ready) {
        try {
          const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
          const res = await lspClient.request("textDocument/hover", {
            textDocument: { uri },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
          });
          if (res?.contents) {
            const raw = Array.isArray(res.contents) ? res.contents : [res.contents];
            const contents = raw.map((c: any) => {
              if (typeof c === "string") return { value: c };
              if (c.language) return { value: `\`\`\`${c.language}\n${c.value}\n\`\`\`` };
              return { value: c.value || "" };
            }).filter((c: any) => c.value);
            if (contents.length) {
              return {
                contents,
                range: res.range ? lspRangeToMonaco(M, res.range) : undefined,
              };
            }
          }
        } catch { /* fall back to ELF symbol hover */ }
      }
      const word = model.getWordAtPosition(position);
      if (!word?.word) return null;
      const sym = (state.symbolsCache || []).find((s: any) => s.name === word.word || s.qualified_name === word.word);
      if (!sym) return null;
      const addr = sym.address !== null && sym.address !== undefined
        ? `0x${sym.address.toString(16).padStart(8, "0")}`
        : "N/A";
      return {
        range: new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn),
        contents: [{
          value: `**${sym.name}** — \`${sym.scalar_type || "?"}\` @ \`${addr}\` (${sym.region_kind || "unknown"}, ${sym.writability || "ro"})`,
        }],
      };
    },
  });

  M.languages.registerReferenceProvider(["c", "cpp"], {
    provideReferences: async (model: any, position: any, context: any) => {
      if (!lspClient.ready) return [];
      try {
        const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
        const res = await lspClient.request("textDocument/references", {
          textDocument: { uri },
          position: { line: position.lineNumber - 1, character: position.column - 1 },
          context: { includeDeclaration: context?.includeDeclaration !== false },
        });
        return lspLocationsToMonaco(M, res);
      } catch {
        return [];
      }
    },
  });

  M.languages.registerRenameProvider(["c", "cpp"], {
    provideRenameEdits: async (model: any, position: any, newName: string) => {
      if (!lspClient.ready) return null;
      try {
        const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
        const res = await lspClient.request("textDocument/rename", {
          textDocument: { uri },
          position: { line: position.lineNumber - 1, character: position.column - 1 },
          newName,
        });
        if (!res) return null;
        const edits: any[] = [];
        const pushChanges = (uriStr: string, textEdits: any[]) => {
          const p = lspClient.pathFromUri(uriStr);
          if (!p) return;
          const resource = pathToMonacoUri(p);
          for (const te of textEdits || []) {
            edits.push({
              resource,
              textEdit: { range: lspRangeToMonaco(M, te.range), text: te.newText },
            });
          }
        };
        if (res.changes) {
          for (const [u, tes] of Object.entries(res.changes)) pushChanges(u, tes as any[]);
        }
        if (Array.isArray(res.documentChanges)) {
          for (const dc of res.documentChanges) {
            if (dc.textDocument?.uri && Array.isArray(dc.edits)) {
              pushChanges(dc.textDocument.uri, dc.edits);
            }
          }
        }
        return { edits };
      } catch {
        return null;
      }
    },
  });

  M.editor.registerEditorOpener({
    openCodeEditor: (_source: any, resource: any, selectionOrPosition: any) => {
      const targetPath = monacoUriToPath(resource);
      if (!targetPath) return false;
      const targetLine = selectionOrPosition?.startLineNumber || selectionOrPosition?.lineNumber || 1;
      openEditorFile(targetPath, targetLine, null, true);
      return true;
    },
  });

  // Delegate IDE shortcuts inside Monaco through unified CommandRegistry.
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.KeyN, () => commandRegistry.execute("file.new"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.KeyS, () => commandRegistry.execute("file.save"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyMod.Alt | M.KeyCode.KeyF, () => commandRegistry.execute("edit.findInFiles"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.KeyP, () => commandRegistry.execute("tools.quickOpen"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyMod.Shift | M.KeyCode.KeyP, () => commandRegistry.execute("tools.palette"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.KeyJ, () => commandRegistry.execute("view.togglePanel"));
  monacoEditor.addCommand(M.KeyCode.F7, () => commandRegistry.execute("project.build"));
  monacoEditor.addCommand(M.KeyMod.Alt | M.KeyCode.F7, () => commandRegistry.execute("project.options"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.KeyF5, () => commandRegistry.execute("debug.toggle"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyMod.Shift | M.KeyCode.F5, () => {
    if (state.activeSession) commandRegistry.execute("debug.reset");
  });
  monacoEditor.addCommand(M.KeyCode.F5, () => {
    if (state.activeSession) commandRegistry.execute("debug.continue");
  });
  monacoEditor.addCommand(M.KeyCode.F9, () => commandRegistry.execute("debug.toggleBreakpoint"));
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyMod.Shift | M.KeyCode.KeyB, () => commandRegistry.execute("debug.breakpoints"));
  monacoEditor.addAction({
    id: "mcu.editConditionalBreakpoint",
    label: "编辑条件断点 (Edit Conditional Breakpoint)…",
    contextMenuGroupId: "navigation",
    contextMenuOrder: 20,
    run: (ed: any) => {
      const pos = ed?.getPosition();
      if (!state.activeTabPath || !pos?.lineNumber) return;
      const ln = pos.lineNumber;
      const base = (state.activeTabPath.split(/[\\/]/).pop() || "").toLowerCase();
      const bound = (state.boundBreakpoints || []).find((b) => {
        if (b.kind === "watchpoint") return false;
        const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
        return bf === base && (b.line === ln || b.requested_line === ln);
      });
      const saved = getSavedConfigForSource(state.activeTabPath, ln);
      openBreakpointsDialog({
        expression: `${state.activeTabPath}:${ln}`,
        condition: bound?.condition || saved?.condition || "",
        count: bound?.hit_count_target ?? saved?.hit_count_target ?? 1,
        command: bound?.command || saved?.command || "",
        editId: bound?.id,
      });
    },
  });
  monacoEditor.addCommand(M.KeyCode.F10, () => {
    if (state.activeSession) commandRegistry.execute("debug.stepOver");
  });
  monacoEditor.addCommand(M.KeyMod.CtrlCmd | M.KeyCode.F10, () => {
    if (state.activeSession) commandRegistry.execute("debug.runToCursor");
  });
  monacoEditor.addCommand(M.KeyCode.F11, () => {
    if (state.activeSession) commandRegistry.execute("debug.stepIn");
  });
  monacoEditor.addCommand(M.KeyMod.Shift | M.KeyCode.F11, () => {
    if (state.activeSession) commandRegistry.execute("debug.stepOut");
  });
  monacoEditor.addCommand(M.KeyMod.Alt | M.KeyCode.LeftArrow, () => commandRegistry.execute("edit.navBack"));
  monacoEditor.addCommand(M.KeyMod.Alt | M.KeyCode.RightArrow, () => commandRegistry.execute("edit.navFwd"));
}
