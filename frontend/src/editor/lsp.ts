import { $, STUDIO_TOKEN, api, displayPath, logEvent, normalizePathKey, state } from "../core/state";
import type { OpenTab } from "../core/types";

export const FALLBACK_CPP_KEYWORDS = [
  "uint32_t", "uint16_t", "uint8_t", "int32_t", "int16_t", "int8_t",
  "float", "double", "void", "bool", "char", "int", "unsigned", "signed",
  "volatile", "static", "const", "constexpr", "extern", "inline", "struct",
  "typedef", "enum", "union", "class", "namespace", "return", "sizeof",
  "if", "else", "for", "while", "do", "switch", "case", "break", "continue",
  "nullptr", "NULL", "true", "false", "HAL_OK", "HAL_ERROR",
];

export const lspClient = {
  ws: null as WebSocket | null,
  nextId: 1,
  pending: new Map<number, { resolve: (v: any) => void; reject: (e: Error) => void; timer: any }>(),
  ready: false,
  connecting: false,
  available: false,
  clangdPath: null as string | null,
  projectPath: null as string | null,
  targetName: null as string | null,
  openedUris: new Set<string>(),
  changeTimers: new Map<string, any>(),

  uriForPath(filePath: string): string {
    const clean = displayPath(filePath).replace(/\\/g, "/");
    const prefixed = /^[a-zA-Z]:/.test(clean) ? `/${clean}` : clean;
    return `file://${prefixed.split("/").map(encodeURIComponent).join("/").replace(/^\/([a-zA-Z])%3A/, "/$1:")}`;
  },

  pathFromUri(uriStr: string): string {
    if (!uriStr || !uriStr.startsWith("file://")) return "";
    let p = uriStr.slice("file://".length);
    try { p = decodeURIComponent(p); } catch { /* keep raw */ }
    return p.replace(/^\/([a-zA-Z]:)/, "$1").replace(/\//g, "\\");
  },

  isCppTab(tab: OpenTab | null | undefined): boolean {
    const lang = tab?.model?.getLanguageId?.() || "";
    return lang === "c" || lang === "cpp";
  },

  updateStatusBadge(): void {
    const pill = $("lspStatus");
    if (!pill) return;
    if (this.ready) {
      pill.textContent = "C/C++: clangd";
      pill.classList.add("lsp-active");
      pill.title = `clangd LSP 已连接: ${this.clangdPath || ""}`;
    } else if (this.connecting) {
      pill.textContent = "C/C++: LSP…";
      pill.classList.remove("lsp-active");
      pill.title = "正在连接 clangd LSP…";
    } else {
      pill.textContent = "C/C++: Index";
      pill.classList.remove("lsp-active");
      pill.title = "内置 cpp_index 引擎（安装 LLVM clangd 后自动升级为语义级 LSP）";
    }
  },

  disconnect(): void {
    for (const timer of this.changeTimers.values()) clearTimeout(timer);
    this.changeTimers.clear();
    for (const p of this.pending.values()) {
      clearTimeout(p.timer);
      p.reject(new Error("LSP disconnected"));
    }
    this.pending.clear();
    this.openedUris.clear();
    if (this.ws) {
      const old = this.ws;
      this.ws = null;
      try { old.close(); } catch { /* ignore */ }
    }
    this.ready = false;
    this.connecting = false;
    if (window.monaco?.editor) {
      for (const tab of state.openTabs) {
        if (tab.model) window.monaco.editor.setModelMarkers(tab.model, "clangd-lsp", []);
      }
    }
    this.updateStatusBadge();
  },

  sendRaw(obj: any): boolean {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return false;
    this.ws.send(JSON.stringify(obj));
    return true;
  },

  notify(method: string, params: any): void {
    if (!this.ready && method !== "initialized") return;
    this.sendRaw({ jsonrpc: "2.0", method, params });
  },

  request(method: string, params: any, timeoutMs = 8000): Promise<any> {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
      return Promise.reject(new Error("LSP not connected"));
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`LSP timeout: ${method}`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, timer });
      this.sendRaw({ jsonrpc: "2.0", id, method, params });
    });
  },

  handleMessage(raw: string): void {
    let msg: any;
    try { msg = JSON.parse(raw); } catch { return; }
    if (msg.id !== undefined && this.pending.has(msg.id)) {
      const entry = this.pending.get(msg.id)!;
      this.pending.delete(msg.id);
      clearTimeout(entry.timer);
      if (msg.error) entry.reject(new Error(msg.error.message || "LSP error"));
      else entry.resolve(msg.result);
      return;
    }
    if (msg.method === "textDocument/publishDiagnostics" && msg.params?.uri && window.monaco?.editor) {
      const targetKey = normalizePathKey(this.pathFromUri(msg.params.uri));
      const tab = state.openTabs.find((t) => normalizePathKey(t.path) === targetKey);
      if (!tab?.model) return;
      const maxLine = tab.model.getLineCount();
      const markers = (msg.params.diagnostics || []).map((d: any) => {
        const r = d.range || { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } };
        const sLine = Math.max(1, Math.min((r.start?.line || 0) + 1, maxLine));
        const eLine = Math.max(sLine, Math.min((r.end?.line || 0) + 1, maxLine));
        const sev = d.severity === 1
          ? window.monaco.MarkerSeverity.Error
          : d.severity === 2
            ? window.monaco.MarkerSeverity.Warning
            : d.severity === 4
              ? window.monaco.MarkerSeverity.Hint
              : window.monaco.MarkerSeverity.Info;
        return {
          severity: sev,
          message: d.message || "",
          startLineNumber: sLine,
          startColumn: (r.start?.character || 0) + 1,
          endLineNumber: eLine,
          endColumn: Math.max((r.end?.character || 0) + 1, sLine === eLine ? (r.start?.character || 0) + 2 : 1),
          source: "clangd-lsp",
        };
      });
      window.monaco.editor.setModelMarkers(tab.model, "clangd-lsp", markers);
    }
  },

  async connect(projectPath: string | null | undefined, targetName?: string | null): Promise<void> {
    this.disconnect();
    this.projectPath = projectPath || null;
    this.targetName = targetName || null;
    if (!projectPath) return;

    try {
      const { json } = await api("/api/lang/lsp/status");
      this.available = Boolean(json.ok && json.data?.available);
      this.clangdPath = json.data?.path || null;
    } catch {
      this.available = false;
      this.clangdPath = null;
    }
    if (!this.available) {
      this.updateStatusBadge();
      return;
    }

    this.connecting = true;
    this.updateStatusBadge();
    const wsProto = location.protocol === "https:" ? "wss:" : "ws:";
    const url = `${wsProto}//${location.host}/api/lang/lsp/ws?token=${encodeURIComponent(STUDIO_TOKEN)}&project_path=${encodeURIComponent(projectPath)}&target=${encodeURIComponent(targetName || "")}`;
    const ws = new WebSocket(url);
    this.ws = ws;

    ws.onmessage = (ev) => {
      if (typeof ev.data === "string") this.handleMessage(ev.data);
    };
    ws.onclose = () => {
      if (this.ws === ws) this.disconnect();
    };
    ws.onerror = () => {
      if (this.ws === ws) this.disconnect();
    };
    ws.onopen = async () => {
      if (this.ws !== ws) return;
      try {
        const rootBase = state.project?.base_dir || projectPath;
        await this.request("initialize", {
          processId: null,
          rootUri: this.uriForPath(rootBase),
          capabilities: {
            textDocument: {
              synchronization: { didSave: true },
              completion: { completionItem: { snippetSupport: false } },
              hover: { contentFormat: ["markdown", "plaintext"] },
              definition: { linkSupport: true },
              references: {},
              rename: {},
              publishDiagnostics: {},
            },
          },
        }, 15000);
        if (this.ws !== ws) return;
        this.notify("initialized", {});
        this.connecting = false;
        this.ready = true;
        this.updateStatusBadge();
        logEvent(`LSP clangd ready (${this.clangdPath || "clangd"}).`, "ok");
        for (const tab of state.openTabs) {
          if (this.isCppTab(tab)) this.didOpen(tab);
        }
      } catch (err: any) {
        logEvent(`LSP init failed (using cpp_index fallback): ${err?.message || err}`, "info");
        if (this.ws === ws) this.disconnect();
      }
    };
  },

  didOpen(tab: OpenTab): void {
    if (!this.ready || !this.isCppTab(tab)) return;
    const uri = this.uriForPath(tab.path);
    if (this.openedUris.has(uri)) return;
    this.openedUris.add(uri);
    tab.lspVersion = 1;
    this.notify("textDocument/didOpen", {
      textDocument: {
        uri,
        languageId: tab.model.getLanguageId(),
        version: tab.lspVersion,
        text: tab.model.getValue(),
      },
    });
  },

  didChange(tab: OpenTab): void {
    if (!this.ready || !this.isCppTab(tab)) return;
    const uri = this.uriForPath(tab.path);
    if (!this.openedUris.has(uri)) {
      this.didOpen(tab);
      return;
    }
    const prev = this.changeTimers.get(uri);
    if (prev) clearTimeout(prev);
    this.changeTimers.set(uri, setTimeout(() => {
      this.changeTimers.delete(uri);
      if (!this.ready || !tab.model) return;
      tab.lspVersion = (tab.lspVersion || 1) + 1;
      this.notify("textDocument/didChange", {
        textDocument: { uri, version: tab.lspVersion },
        contentChanges: [{ text: tab.model.getValue() }],
      });
    }, 120));
  },

  didSave(tab: OpenTab): void {
    if (!this.ready || !this.isCppTab(tab)) return;
    const uri = this.uriForPath(tab.path);
    const pendingTimer = this.changeTimers.get(uri);
    if (pendingTimer) {
      clearTimeout(pendingTimer);
      this.changeTimers.delete(uri);
      tab.lspVersion = (tab.lspVersion || 1) + 1;
      this.notify("textDocument/didChange", {
        textDocument: { uri, version: tab.lspVersion },
        contentChanges: [{ text: tab.model.getValue() }],
      });
    }
    this.notify("textDocument/didSave", { textDocument: { uri } });
  },

  didClose(tab: OpenTab | null | undefined): void {
    if (!tab?.path) return;
    const uri = this.uriForPath(tab.path);
    const prev = this.changeTimers.get(uri);
    if (prev) {
      clearTimeout(prev);
      this.changeTimers.delete(uri);
    }
    if (!this.ready || !this.openedUris.has(uri)) return;
    this.openedUris.delete(uri);
    this.notify("textDocument/didClose", { textDocument: { uri } });
  },
};

export function mapLspCompletionKind(M: any, lspKind: number): number {
  const K = M.languages.CompletionItemKind;
  const map: Record<number, number> = {
    1: K.Text, 2: K.Method, 3: K.Function, 4: K.Constructor, 5: K.Field,
    6: K.Variable, 7: K.Class, 8: K.Interface, 9: K.Module, 10: K.Property,
    11: K.Unit, 12: K.Value, 13: K.Enum, 14: K.Keyword, 15: K.Snippet,
    16: K.Color, 17: K.File, 18: K.Reference, 19: K.Folder, 20: K.EnumMember,
    21: K.Constant, 22: K.Struct, 23: K.Event, 24: K.Operator, 25: K.TypeParameter,
  };
  return map[lspKind] ?? K.Text;
}

export function lspRangeToMonaco(M: any, r: any): any {
  return new M.Range(
    (r?.start?.line || 0) + 1,
    (r?.start?.character || 0) + 1,
    (r?.end?.line || 0) + 1,
    (r?.end?.character || 0) + 1,
  );
}

export function lspLocationsToMonaco(M: any, result: any): any[] {
  if (!result) return [];
  const arr = Array.isArray(result) ? result : [result];
  const out: any[] = [];
  for (const loc of arr) {
    const uriStr = loc.targetUri || loc.uri;
    const rng = loc.targetSelectionRange || loc.targetRange || loc.range;
    if (!uriStr) continue;
    const p = lspClient.pathFromUri(uriStr);
    if (!p) continue;
    out.push({ uri: window.monaco.Uri.file(displayPath(p).replace(/\\/g, "/")), range: lspRangeToMonaco(M, rng) });
  }
  return out;
}
