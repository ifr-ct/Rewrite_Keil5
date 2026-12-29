import { $, activateTab, api, displayPath, el, setBottomPanelOpen, state } from "../core/state";
import { getMonacoEditor } from "./monaco";
import { getCaretContext, jumpToLine, openEditorFile } from "./tabs";

export function isFindDialogOpen(): boolean {
  const dlg = $("findDialog");
  return Boolean(dlg?.matches?.(":popover-open") || dlg?.hasAttribute("open"));
}

export function showFindDialog(): void {
  const dlg = $("findDialog");
  if (typeof dlg.showPopover === "function") {
    if (!dlg.matches(":popover-open")) dlg.showPopover();
  } else if (!dlg.hasAttribute("open")) {
    dlg.show();
  }
}

export function hideFindDialog(): void {
  const dlg = $("findDialog");
  if (typeof dlg.hidePopover === "function" && dlg.matches(":popover-open")) {
    dlg.hidePopover();
  } else if (dlg.hasAttribute("open")) {
    dlg.close();
  }
}

export function recordFindHistory(q: string): void {
  if (!q) return;
  state.findHistory = [q, ...state.findHistory.filter((x) => x !== q)].slice(0, 15);
  const dl = $("findHistoryList");
  dl.replaceChildren();
  for (const item of state.findHistory) dl.appendChild(el("option", { value: item }));
}

export function getSelectedOrWordQuery(): string {
  const monacoEditor = getMonacoEditor();
  const model = monacoEditor?.getModel();
  const sel = monacoEditor?.getSelection();
  if (model && sel && !sel.isEmpty()) {
    const text = model.getValueInRange(sel);
    if (text && text.length <= 120 && !text.includes("\n")) return text;
  }
  return getCaretContext().symbol || "";
}

export function openFindInFilesDialog(): void {
  const seed = getSelectedOrWordQuery();
  const input = $("fifFindWhat");
  if (seed && input) input.value = seed;
  showFindDialog();
  if (input) {
    input.focus();
    input.select();
  }
}

export function buildJsSearchRegex(query: string, matchCase: boolean, wholeWord: boolean, useRegex: boolean): RegExp {
  const escaped = useRegex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const pat = wholeWord ? `\\b(?:${escaped})\\b` : escaped;
  return new RegExp(pat, matchCase ? "g" : "gi");
}

export function renderFindResults(data: any): void {
  const box = $("findResultsBox");
  box.replaceChildren();
  box.appendChild(el("div", { class: "find-header", text: data.header || "" }));
  for (const m of data.matches || []) {
    const loc = `${displayPath(m.file)}(${m.line}): `;
    const row = el("button", {
      type: "button",
      class: "find-row",
      onclick: () => openEditorFile(m.file, m.line, null, true).then(() => {
        jumpToLine(m.line, m.column || 1, m.length || 0);
      }),
    }, [
      el("span", { class: "find-loc", text: loc }),
    ]);
    const lt = m.line_text || "";
    const c0 = Math.max(0, (m.column || 1) - 1);
    const len = Math.max(0, m.length || 0);
    if (len > 0 && c0 < lt.length) {
      row.appendChild(document.createTextNode(lt.slice(0, c0)));
      row.appendChild(el("mark", { class: "find-hit", text: lt.slice(c0, c0 + len) }));
      row.appendChild(document.createTextNode(lt.slice(c0 + len)));
    } else {
      row.appendChild(document.createTextNode(lt));
    }
    box.appendChild(row);
  }
  box.appendChild(el("div", { class: "find-footer", text: data.footer || "" }));
  setBottomPanelOpen(true);
  activateTab("btab-find");
}

export function searchLocalTabs(
  tabs: any[],
  q: string,
  fileTypes: string,
  lookLabel: string,
  matchCase: boolean,
  wholeWord: boolean,
  useRegex: boolean,
): any {
  const re = buildJsSearchRegex(q, matchCase, wholeWord, useRegex);
  const matches: any[] = [];
  const matchedFiles = new Set<string>();
  for (const t of tabs) {
    const lines = t.content.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      re.lastIndex = 0;
      const m = re.exec(lines[i]);
      if (m) {
        matches.push({
          file: t.path,
          line: i + 1,
          column: m.index + 1,
          length: m[0].length,
          line_text: lines[i],
        });
        matchedFiles.add(t.path);
        if (matches.length >= 1000) break;
      }
    }
    if (matches.length >= 1000) break;
  }
  const flags: string[] = [];
  if (matchCase) flags.push("Match case");
  if (wholeWord) flags.push("Whole word");
  if (useRegex) flags.push("Regular expression");
  const flagPart = flags.length ? `${flags.join(", ")}, ` : "";
  return {
    header: `Find all "${q}", ${flagPart}${lookLabel}, "${fileTypes || "*.*"}"`,
    footer: `Matching lines: ${matches.length}    Matching files: ${matchedFiles.size}    Total files searched: ${tabs.length}`,
    matches,
  };
}

export async function runFindAllInFiles(forceLookIn?: string): Promise<void> {
  const q = $("fifFindWhat").value;
  if (!q) {
    $("fifStatus").textContent = "请输入查找内容";
    return;
  }
  recordFindHistory(q);
  const fileTypes = $("fifFileTypes").value.trim() || "*.*";
  const lookIn = forceLookIn || $("fifLookIn").value;
  const matchCase = $("fifOptCase").checked;
  const wholeWord = $("fifOptWord").checked;
  const useRegex = $("fifOptRegex").checked;
  const includeSubfolders = $("fifSubfolders").checked;

  if (lookIn === "current_document" || lookIn === "open_documents") {
    const tabs = lookIn === "current_document"
      ? state.openTabs.filter((t) => t.path === state.activeTabPath)
      : state.openTabs;
    if (!tabs.length) {
      $("fifStatus").textContent = "当前无打开文件";
      return;
    }
    try {
      const res = searchLocalTabs(
        tabs,
        q,
        fileTypes,
        lookIn === "current_document" ? "Current Document" : "All Open Documents",
        matchCase,
        wholeWord,
        useRegex,
      );
      renderFindResults(res);
      $("fifStatus").textContent = `${res.matches.length} matches`;
    } catch (err: any) {
      $("fifStatus").textContent = `正则错误: ${err.message}`;
    }
    return;
  }

  const projPath = state.project?.project_path;
  if (!projPath) {
    $("fifStatus").textContent = "请先打开工程";
    return;
  }
  $("fifStatus").textContent = "搜索中…";
  const { json } = await api("/api/project/search", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target: state.activeTarget?.name || undefined,
      query: q,
      file_types: fileTypes,
      look_in: lookIn,
      include_subfolders: includeSubfolders,
      match_case: matchCase,
      whole_word: wholeWord,
      use_regex: useRegex,
    }),
  });
  if (!json.ok) {
    $("fifStatus").textContent = json.error?.message || "搜索失败";
    return;
  }
  renderFindResults(json.data);
  $("fifStatus").textContent = `${json.data.matching_lines} lines / ${json.data.matching_files} files`;
}

export function initFindEvents(): void {
  $("findDialog")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      hideFindDialog();
    }
  }, true);
  $("findCloseBtn").addEventListener("click", hideFindDialog);
  $("fifLookIn").addEventListener("change", (e: any) => {
    $("fifSubfolders").disabled = e.target.value !== "project_folder";
  });
  $("fifFindAllBtn").addEventListener("click", () => {
    runFindAllInFiles();
    hideFindDialog();
  });
  $("fifFindWhat").addEventListener("keydown", (e: KeyboardEvent) => {
    if (!e.isComposing && e.key === "Enter") {
      e.preventDefault();
      runFindAllInFiles();
      hideFindDialog();
    }
  });

  // Draggable Find in Files dialog
  const handle = $("findDragHandle");
  const dlg = $("findDialog");
  let dragging = false;
  let offX = 0;
  let offY = 0;
  handle.addEventListener("pointerdown", (e: PointerEvent) => {
    if ((e.target as HTMLElement).closest("button")) return;
    const r = dlg.getBoundingClientRect();
    dragging = true;
    offX = e.clientX - r.left;
    offY = e.clientY - r.top;
    dlg.style.insetInlineEnd = "auto";
    dlg.style.left = `${r.left}px`;
    dlg.style.top = `${r.top}px`;
    handle.setPointerCapture(e.pointerId);
  });
  handle.addEventListener("pointermove", (e: PointerEvent) => {
    if (!dragging) return;
    const maxX = Math.max(0, window.innerWidth - dlg.offsetWidth);
    const maxY = Math.max(0, window.innerHeight - 40);
    dlg.style.left = `${Math.min(maxX, Math.max(0, e.clientX - offX))}px`;
    dlg.style.top = `${Math.min(maxY, Math.max(0, e.clientY - offY))}px`;
  });
  const stopDrag = (e: PointerEvent) => {
    if (!dragging) return;
    dragging = false;
    try { handle.releasePointerCapture(e.pointerId); } catch { /* ignore */ }
  };
  handle.addEventListener("pointerup", stopDrag);
  handle.addEventListener("pointercancel", stopDrag);
}
