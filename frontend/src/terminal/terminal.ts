import { $, STUDIO_TOKEN, activateTab, api, el, logEvent, setBottomPanelOpen, state } from "../core/state";
import { closeAllMenus } from "../core/shell";

export const termState = {
  groups: [] as Array<{ id: string; panes: string[] }>,
  panes: new Map<string, any>(),
  activeGroupId: null as string | null,
  activeTermId: null as string | null,
  ctxTermId: null as string | null,
  initialized: false,
  groupSeq: 1,
};

export function getXtermTheme(): Record<string, string> {
  const isLight = document.documentElement.getAttribute("data-theme") === "light";
  return isLight
    ? { background: "#f3f3f3", foreground: "#1e1e1e", cursor: "#0066b8", selectionBackground: "#add6ff" }
    : { background: "#181818", foreground: "#cccccc", cursor: "#4ec9b0", selectionBackground: "#264f78" };
}

export function syncTerminalThemes(): void {
  const theme = getXtermTheme();
  for (const p of termState.panes.values()) {
    if (p.term) p.term.options.theme = theme;
  }
}

export function fitPane(p: any): void {
  if (!p?.fit || !p?.term || !p.hostEl?.isConnected) return;
  const rect = p.hostEl.getBoundingClientRect();
  if (rect.width < 20 || rect.height < 20) return;
  try {
    p.fit.fit();
    if (p.ws?.readyState === WebSocket.OPEN) {
      p.ws.send(JSON.stringify({ type: "resize", cols: p.term.cols, rows: p.term.rows }));
    }
  } catch { /* ignore */ }
}

export function fitAllVisiblePanes(): void {
  const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
  if (!ag) return;
  for (const tid of ag.panes) fitPane(termState.panes.get(tid));
}

export function focusActiveTerminalInput(): void {
  if (!termState.activeTermId) return;
  termState.panes.get(termState.activeTermId)?.term?.focus();
}

export async function openTerminalTab(): Promise<void> {
  setBottomPanelOpen(true);
  activateTab("btab-terminal");
  if (!termState.initialized) {
    termState.initialized = true;
    await createTerminal("powershell", false);
  } else {
    requestAnimationFrame(fitAllVisiblePanes);
  }
}

export function attachTermRuntime(p: any): void {
  const hostEl = el("div", { class: "term-xterm-host" });
  p.hostEl = hostEl;

  if (typeof window.Terminal === "function" && typeof window.FitAddon?.FitAddon === "function") {
    const term = new window.Terminal({
      cursorBlink: true,
      fontFamily: '"Cascadia Code", "JetBrains Mono", Consolas, monospace',
      fontSize: 12,
      scrollback: 5000,
      convertEol: false,
      theme: getXtermTheme(),
    });
    const fit = new window.FitAddon.FitAddon();
    term.loadAddon(fit);
    p.term = term;
    p.fit = fit;

    term.attachCustomKeyEventHandler((ev: KeyboardEvent) => {
      if (ev.type !== "keydown") return true;
      const mod = ev.ctrlKey || ev.metaKey;
      const code = ev.code;
      if (
        (mod && ev.shiftKey && (code === "KeyF" || code === "KeyP" || code === "Digit5"))
        || (mod && ev.altKey && code === "KeyF")
        || (mod && !ev.shiftKey && !ev.altKey && code === "KeyS")
        || code === "F7"
      ) {
        return false;
      }
      if (mod && ev.key.toLowerCase() === "c" && term.hasSelection()) {
        navigator.clipboard?.writeText(term.getSelection()).catch(() => {});
        term.clearSelection();
        return false;
      }
      return true;
    });

    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const tok = encodeURIComponent(STUDIO_TOKEN);
    const ws = new WebSocket(`${proto}//${window.location.host}/api/term/ws?term_id=${encodeURIComponent(p.term_id)}&token=${tok}`);
    ws.binaryType = "arraybuffer";
    p.ws = ws;

    const decoder = new TextDecoder("utf-8", { fatal: false });
    ws.addEventListener("open", () => { requestAnimationFrame(() => fitPane(p)); });
    ws.addEventListener("message", (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        term.write(decoder.decode(new Uint8Array(ev.data), { stream: true }));
      } else if (typeof ev.data === "string") {
        term.write(ev.data);
      }
    });
    ws.addEventListener("close", () => { p.exited = true; });

    term.onData((data: string) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "input", data }));
    });
    term.onResize(({ cols, rows }: { cols: number; rows: number }) => {
      if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "resize", cols, rows }));
    });

    let roTimer: any = null;
    const ro = new ResizeObserver(() => {
      clearTimeout(roTimer);
      roTimer = setTimeout(() => fitPane(p), 40);
    });
    ro.observe(hostEl);
    p.ro = ro;
  } else {
    hostEl.appendChild(el("pre", { class: "term-output mono", text: "xterm.js 未加载。" }));
  }
}

export async function createTerminal(shell: string, splitIntoActiveGroup = false): Promise<string | null> {
  const chosenShell = shell === "cmd" ? "cmd" : "powershell";
  const cwd = state.project?.base_dir || undefined;
  const { json } = await api("/api/term/create", {
    method: "POST",
    body: JSON.stringify({ shell: chosenShell, cwd, cols: 100, rows: 24 }),
  });
  if (!json.ok) {
    logEvent(`Terminal create failed: ${json.error?.message || "error"}`, "error");
    return null;
  }
  const d = json.data;
  const pane = { ...d, term: null, fit: null, ws: null, hostEl: null, ro: null, opened: false };
  attachTermRuntime(pane);
  termState.panes.set(d.term_id, pane);

  if (splitIntoActiveGroup && termState.activeGroupId) {
    const g = termState.groups.find((x) => x.id === termState.activeGroupId);
    if (g) g.panes.push(d.term_id);
    else {
      const gid = `grp-${termState.groupSeq++}`;
      termState.groups.push({ id: gid, panes: [d.term_id] });
      termState.activeGroupId = gid;
    }
  } else {
    const gid = `grp-${termState.groupSeq++}`;
    termState.groups.push({ id: gid, panes: [d.term_id] });
    termState.activeGroupId = gid;
  }
  termState.activeTermId = d.term_id;
  renderTerminalUI();
  requestAnimationFrame(() => {
    fitAllVisiblePanes();
    focusActiveTerminalInput();
  });
  return d.term_id;
}

export async function splitActiveTerminal(forceShell?: string): Promise<void> {
  const active = termState.activeTermId ? termState.panes.get(termState.activeTermId) : null;
  const shell = forceShell || active?.shell || $("termShellPicker")?.value || "powershell";
  await createTerminal(shell, true);
}

export async function clearTerminalPane(termId: string | null): Promise<void> {
  if (!termId) return;
  const p = termState.panes.get(termId);
  if (!p) return;
  p.term?.clear();
  await api("/api/term/clear", { method: "POST", body: JSON.stringify({ term_id: termId }) });
}

export async function renameTerminalPane(termId: string | null): Promise<void> {
  if (!termId) return;
  const p = termState.panes.get(termId);
  if (!p) return;
  const next = window.prompt("重命名终端:", p.title);
  if (!next?.trim()) return;
  const { json } = await api("/api/term/rename", {
    method: "POST",
    body: JSON.stringify({ term_id: termId, title: next.trim() }),
  });
  if (json.ok) {
    p.title = next.trim();
    renderTerminalUI();
  }
}

export async function killTerminalPane(termId: string | null): Promise<void> {
  if (!termId) return;
  const p = termState.panes.get(termId);
  if (p) {
    try { p.ro?.disconnect(); } catch { /* ignore */ }
    try { p.ws?.close(); } catch { /* ignore */ }
    try { p.term?.dispose(); } catch { /* ignore */ }
    termState.panes.delete(termId);
  }
  await api("/api/term/kill", { method: "POST", body: JSON.stringify({ term_id: termId }) });
  termState.groups = termState.groups
    .map((g) => ({ ...g, panes: g.panes.filter((id) => id !== termId) }))
    .filter((g) => g.panes.length > 0);
  if (!termState.groups.some((g) => g.id === termState.activeGroupId)) {
    termState.activeGroupId = termState.groups[0]?.id || null;
  }
  const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
  termState.activeTermId = ag?.panes[0] || null;
  renderTerminalUI();
  requestAnimationFrame(fitAllVisiblePanes);
}

export function openTermContextMenu(termId: string, e: MouseEvent): void {
  e.preventDefault();
  termState.ctxTermId = termId;
  const anchor = $("termCtxAnchor");
  const menu = $("termContextMenu");
  anchor.style.left = `${e.clientX}px`;
  anchor.style.top = `${e.clientY}px`;
  try {
    menu.showPopover({ source: anchor });
    if (!CSS.supports("position-area", "block-end")) {
      menu.style.left = `${Math.min(e.clientX, window.innerWidth - 220)}px`;
      menu.style.top = `${Math.min(e.clientY, window.innerHeight - 180)}px`;
    }
  } catch { /* ignore */ }
}

export function renderTerminalUI(): void {
  const panesWrap = $("termPanesContainer");
  const listWrap = $("termListSidebar");
  panesWrap.replaceChildren();
  listWrap.replaceChildren();

  const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
  const activePane = termState.activeTermId ? termState.panes.get(termState.activeTermId) : null;
  $("termStatusLabel").textContent = activePane
    ? `${activePane.shell} · ConPTY · ${activePane.title} (${termState.panes.size} 终端)`
    : "未启动终端";

  if (ag) {
    for (const tid of ag.panes) {
      const p = termState.panes.get(tid);
      if (!p) continue;
      const isActive = tid === termState.activeTermId;
      const paneEl = el("div", {
        class: isActive ? "term-pane active" : "term-pane",
        "data-term-id": tid,
        onclick: () => {
          termState.activeTermId = tid;
          document.querySelectorAll(".term-pane").forEach((n) => n.classList.toggle("active", (n as HTMLElement).dataset.termId === tid));
          p.term?.focus();
        },
        oncontextmenu: (e: MouseEvent) => openTermContextMenu(tid, e),
      }, [
        el("div", { class: "term-pane-head" }, [
          el("span", { class: "mono", text: p.shell === "cmd" ? "C:\\>" : ">_" }),
          el("span", { class: "term-pane-title mono", text: p.title, title: p.cwd }),
          el("button", { type: "button", class: "btn btn-xs", text: "◫", title: "拆分此终端", onclick: (e: Event) => { e.stopPropagation(); termState.activeTermId = tid; splitActiveTerminal(); } }),
          el("button", { type: "button", class: "btn btn-xs", text: "⌫", title: "清屏", onclick: (e: Event) => { e.stopPropagation(); clearTerminalPane(tid); } }),
          el("button", { type: "button", class: "btn btn-xs", text: "×", title: "终止", onclick: (e: Event) => { e.stopPropagation(); killTerminalPane(tid); } }),
        ]),
        p.hostEl,
      ]);
      panesWrap.appendChild(paneEl);
      if (p.term && !p.opened) {
        p.term.open(p.hostEl);
        p.opened = true;
      }
    }
    requestAnimationFrame(fitAllVisiblePanes);
  } else {
    panesWrap.appendChild(el("div", { class: "muted small", style: "padding:12px", text: "无活动终端。点击“+ 新建”启动 PowerShell 或 CMD（ConPTY 真伪终端）。" }));
  }

  for (const g of termState.groups) {
    g.panes.forEach((tid, idx) => {
      const p = termState.panes.get(tid);
      if (!p) return;
      const isChild = g.panes.length > 1 && idx > 0;
      const prefix = isChild ? (idx === g.panes.length - 1 ? "└ " : "├ ") : "";
      const item = el("div", {
        class: `term-list-item${isChild ? " child" : ""}${tid === termState.activeTermId ? " active" : ""}`,
        onclick: () => {
          termState.activeGroupId = g.id;
          termState.activeTermId = tid;
          renderTerminalUI();
          requestAnimationFrame(() => {
            fitAllVisiblePanes();
            focusActiveTerminalInput();
          });
        },
        oncontextmenu: (e: MouseEvent) => openTermContextMenu(tid, e),
      }, [
        el("span", { class: "mono muted", text: prefix + (p.shell === "cmd" ? "cmd" : "ps") }),
        el("span", { class: "term-list-name mono", text: p.title, title: `${p.shell} — ${p.cwd}` }),
        el("button", { type: "button", class: "btn btn-xs", text: "×", title: "终止", onclick: (e: Event) => { e.stopPropagation(); killTerminalPane(tid); } }),
      ]);
      listWrap.appendChild(item);
    });
  }
}

export function initTerminal(): void {
  $("btab-terminal")?.addEventListener("click", () => {
    if (!termState.initialized) {
      termState.initialized = true;
      createTerminal("powershell", false);
    } else {
      requestAnimationFrame(fitAllVisiblePanes);
    }
  });
  $("termNewBtn")?.addEventListener("click", () => createTerminal($("termShellPicker").value, false));
  $("termSplitBtn")?.addEventListener("click", () => splitActiveTerminal());
  $("termClearBtn")?.addEventListener("click", () => clearTerminalPane(termState.activeTermId));
  $("termKillBtn")?.addEventListener("click", () => killTerminalPane(termState.activeTermId));
  $("termContextMenu")?.querySelectorAll("[data-term-cmd]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const cmd = (btn as HTMLElement).dataset.termCmd;
      const tid = termState.ctxTermId || termState.activeTermId;
      closeAllMenus();
      if (!tid) return;
      termState.activeTermId = tid;
      if (cmd === "split-ps") splitActiveTerminal("powershell");
      else if (cmd === "split-cmd") splitActiveTerminal("cmd");
      else if (cmd === "rename") renameTerminalPane(tid);
      else if (cmd === "clear") clearTerminalPane(tid);
      else if (cmd === "kill") killTerminalPane(tid);
    });
  });
}
