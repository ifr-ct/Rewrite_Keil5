import { $, api, el, logEvent } from "./state";

interface IconThemeSummary {
  id: string;
  label: string;
  source: string;
  ext_id?: string | null;
  has_folder_icons: boolean;
  removable: boolean;
}

interface IconFontDef {
  id: string;
  src: Array<{ path: string; format?: string }>;
  weight?: string;
  style?: string;
  size?: string;
}

interface IconDef {
  iconPath?: string;
  fontCharacter?: string;
  fontColor?: string;
  fontSize?: string;
  fontId?: string;
}

interface VsCodeIconThemeData {
  fonts?: IconFontDef[];
  iconDefinitions?: Record<string, IconDef>;
  file?: string;
  folder?: string;
  folderExpanded?: string;
  fileNames?: Record<string, string>;
  fileExtensions?: Record<string, string>;
  folderNames?: Record<string, string>;
  folderNamesExpanded?: Record<string, string>;
  languageIds?: Record<string, string>;
  hidesExplorerArrows?: boolean;
  light?: Partial<VsCodeIconThemeData>;
}

interface ResolvedIcon {
  kind: "font" | "image";
  char?: string;
  color?: string;
  fontFamily?: string;
  fontSize?: string;
  src?: string;
}

const STORAGE_THEME_KEY = "mcu-ide-icon-theme";
const STORAGE_OVERRIDES_KEY = "mcu-ide-icon-overrides";

let themesList: IconThemeSummary[] = [];
let activeThemeId = "vs-seti";
let activeThemeData: VsCodeIconThemeData | null = null;
let overrides: Record<string, string> = {};
let fontFamilyMap = new Map<string, { family: string; size?: string }>();
let defaultFontId = "";
let refreshCallbacks: Array<() => void> = [];
let dialogInitialized = false;

function loadSavedOverrides(): Record<string, string> {
  try {
    const raw = localStorage.getItem(STORAGE_OVERRIDES_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const clean: Record<string, string> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (typeof v === "string" && v.trim()) clean[k.toLowerCase()] = v.trim();
    }
    return clean;
  } catch {
    return {};
  }
}

function isLightMode(): boolean {
  const attr = document.documentElement.getAttribute("data-theme");
  if (attr === "light") return true;
  if (attr === "dark") return false;
  return Boolean(window.matchMedia?.("(prefers-color-scheme: light)")?.matches);
}

function sanitizeFontFamily(themeId: string, fontId: string): string {
  return `mcu-icon-${themeId}-${fontId}`.replace(/[^a-zA-Z0-9_-]/g, "_");
}

function decodeFontCharacter(raw: string | undefined): string {
  if (!raw) return "";
  if (raw.startsWith("\\")) {
    const hex = raw.slice(1).trim();
    const cp = Number.parseInt(hex, 16);
    if (Number.isFinite(cp) && cp >= 0 && cp <= 0x10ffff) {
      return String.fromCodePoint(cp);
    }
  }
  return raw;
}

function injectFontStyles(themeId: string, theme: VsCodeIconThemeData): void {
  fontFamilyMap = new Map();
  defaultFontId = "";
  const cssLines: string[] = [];

  for (const f of theme.fonts || []) {
    if (!f.id || !f.src?.length) continue;
    const family = sanitizeFontFamily(themeId, f.id);
    const srcList = f.src
      .map((s) => {
        const fmt = s.format ? ` format("${s.format}")` : "";
        return `url("${s.path}")${fmt}`;
      })
      .join(", ");
    cssLines.push(
      `@font-face { font-family: "${family}"; src: ${srcList}; font-weight: ${f.weight || "normal"}; font-style: ${f.style || "normal"}; font-display: block; }`,
    );
    fontFamilyMap.set(f.id, { family, size: f.size });
    if (!defaultFontId) defaultFontId = f.id;
  }

  let styleEl = document.getElementById("mcuIconThemeStyle") as HTMLStyleElement | null;
  if (!styleEl) {
    styleEl = document.createElement("style");
    styleEl.id = "mcuIconThemeStyle";
    document.head.appendChild(styleEl);
  }
  styleEl.textContent = cssLines.join("\n");
}

function detectVsCodeLanguageId(fileName: string): string {
  const lower = fileName.toLowerCase();
  if (lower === "cmakelists.txt") return "makefile";
  if (lower === "makefile" || lower === "gnumakefile") return "makefile";
  const dot = lower.lastIndexOf(".");
  const ext = dot >= 0 ? lower.slice(dot + 1) : "";
  switch (ext) {
    case "c":
      return "c";
    case "cc":
    case "cpp":
    case "cxx":
    case "c++":
    case "cp":
      return "cpp";
    case "h":
    case "hh":
    case "hpp":
    case "hxx":
    case "h++":
    case "inl":
      return "cpp";
    case "s":
    case "asm":
      return "asm";
    case "rs":
      return "rust";
    case "py":
      return "python";
    case "ts":
    case "mts":
    case "cts":
      return "typescript";
    case "tsx":
      return "typescriptreact";
    case "js":
    case "mjs":
    case "cjs":
      return "javascript";
    case "jsx":
      return "javascriptreact";
    case "json":
    case "jsonc":
      return "json";
    case "xml":
    case "uvprojx":
    case "uvoptx":
    case "uvproj":
    case "uvopt":
    case "svd":
    case "pdsc":
    case "gpdsc":
      return "xml";
    case "yaml":
    case "yml":
      return "yaml";
    case "toml":
    case "ini":
    case "cfg":
    case "conf":
    case "dbgconf":
    case "sct":
    case "ld":
    case "icf":
    case "uvguix":
      return "properties";
    case "md":
    case "markdown":
      return "markdown";
    case "sh":
    case "bash":
      return "shellscript";
    case "ps1":
    case "psm1":
      return "powershell";
    case "bat":
    case "cmd":
      return "bat";
    case "html":
    case "htm":
      return "html";
    case "css":
      return "css";
    case "cmake":
      return "makefile";
    case "sql":
      return "sql";
    case "go":
      return "go";
    case "java":
      return "java";
    default:
      return "";
  }
}

function getEffectiveMaps(theme: VsCodeIconThemeData): {
  defs: Record<string, IconDef>;
  fileNames: Record<string, string>;
  fileExtensions: Record<string, string>;
  folderNames: Record<string, string>;
  folderNamesExpanded: Record<string, string>;
  languageIds: Record<string, string>;
  defaultFile?: string;
  defaultFolder?: string;
  defaultFolderExpanded?: string;
} {
  const light = isLightMode() ? theme.light : undefined;
  return {
    defs: { ...(theme.iconDefinitions || {}), ...(light?.iconDefinitions || {}) },
    fileNames: { ...(theme.fileNames || {}), ...(light?.fileNames || {}) },
    fileExtensions: { ...(theme.fileExtensions || {}), ...(light?.fileExtensions || {}) },
    folderNames: { ...(theme.folderNames || {}), ...(light?.folderNames || {}) },
    folderNamesExpanded: { ...(theme.folderNamesExpanded || {}), ...(light?.folderNamesExpanded || {}) },
    languageIds: { ...(theme.languageIds || {}), ...(light?.languageIds || {}) },
    defaultFile: light?.file || theme.file,
    defaultFolder: light?.folder || theme.folder,
    defaultFolderExpanded: light?.folderExpanded || theme.folderExpanded,
  };
}

function resolveDefKey(
  defs: Record<string, IconDef>,
  key: string | undefined,
): ResolvedIcon | null {
  if (!key) return null;
  const def = defs[key];
  if (!def) return null;
  if (def.iconPath) {
    return { kind: "image", src: def.iconPath };
  }
  if (def.fontCharacter) {
    const fId = def.fontId || defaultFontId;
    const fMeta = fontFamilyMap.get(fId);
    return {
      kind: "font",
      char: decodeFontCharacter(def.fontCharacter),
      color: def.fontColor,
      fontFamily: fMeta?.family,
      fontSize: def.fontSize || fMeta?.size,
    };
  }
  return null;
}

function lookupFileKey(
  nameLower: string,
  maps: ReturnType<typeof getEffectiveMaps>,
): string | undefined {
  if (maps.fileNames[nameLower]) return maps.fileNames[nameLower];
  // Match case-insensitive fileNames if theme stored uppercase keys
  for (const [k, v] of Object.entries(maps.fileNames)) {
    if (k.toLowerCase() === nameLower) return v;
  }

  // Embedded toolchain friendly defaults when theme has no explicit entry
  if (nameLower.endsWith(".axf") || nameLower.endsWith(".elf") || nameLower.endsWith(".hex") || nameLower.endsWith(".bin")) {
    if (maps.fileExtensions.hex) return maps.fileExtensions.hex;
    if (maps.defs._binary) return "_binary";
  }
  if (nameLower.endsWith(".uvprojx") || nameLower.endsWith(".uvoptx") || nameLower.endsWith(".svd") || nameLower.endsWith(".pdsc")) {
    if (maps.languageIds.xml) return maps.languageIds.xml;
  }
  if (nameLower.endsWith(".sct") || nameLower.endsWith(".ld") || nameLower.endsWith(".icf") || nameLower.endsWith(".dbgconf")) {
    if (maps.fileExtensions.config) return maps.fileExtensions.config;
    if (maps.fileExtensions.ini) return maps.fileExtensions.ini;
  }
  if (nameLower.endsWith(".cmake")) {
    if (maps.fileNames["cmakelists.txt"]) return maps.fileNames["cmakelists.txt"];
  }

  // Longest multi-dot extension match first (e.g. spec.ts, css.map)
  let dotIdx = nameLower.indexOf(".");
  while (dotIdx >= 0 && dotIdx + 1 < nameLower.length) {
    const ext = nameLower.slice(dotIdx + 1);
    if (maps.fileExtensions[ext]) return maps.fileExtensions[ext];
    dotIdx = nameLower.indexOf(".", dotIdx + 1);
  }

  const langId = detectVsCodeLanguageId(nameLower);
  if (langId && maps.languageIds[langId]) return maps.languageIds[langId];
  return maps.defaultFile;
}

export function resolveFileIcon(fileName: string): ResolvedIcon | null {
  if (!activeThemeData) return null;
  const base = (fileName.split(/[\\/]/).pop() || fileName).toLowerCase();
  const maps = getEffectiveMaps(activeThemeData);

  // 1. User custom override (exact filename -> ext without dot -> ext with dot)
  const dot = base.lastIndexOf(".");
  const extNoDot = dot >= 0 ? base.slice(dot + 1) : "";
  const extWithDot = dot >= 0 ? base.slice(dot) : "";
  const ov = overrides[base] || (extNoDot ? overrides[extNoDot] : "") || (extWithDot ? overrides[extWithDot] : "");
  if (ov) {
    const direct = resolveDefKey(maps.defs, ov);
    if (direct) return direct;
    const aliased = lookupFileKey(ov.startsWith(".") ? `x${ov}` : ov, maps);
    const resolvedAlias = resolveDefKey(maps.defs, aliased);
    if (resolvedAlias) return resolvedAlias;
  }

  const key = lookupFileKey(base, maps);
  return resolveDefKey(maps.defs, key) || resolveDefKey(maps.defs, maps.defaultFile);
}

function renderResolvedIcon(icon: ResolvedIcon | null, cls = "file-icon"): HTMLElement {
  const span = document.createElement("span");
  span.className = cls;
  span.setAttribute("aria-hidden", "true");
  if (!icon) return span;

  if (icon.kind === "image" && icon.src) {
    const img = document.createElement("img");
    img.className = "file-icon-img";
    img.src = icon.src;
    img.alt = "";
    img.loading = "lazy";
    span.appendChild(img);
  } else if (icon.kind === "font" && icon.char) {
    span.textContent = icon.char;
    if (icon.fontFamily) span.style.fontFamily = `"${icon.fontFamily}"`;
    if (icon.color) span.style.color = icon.color;
    if (icon.fontSize) span.style.fontSize = icon.fontSize;
  }
  return span;
}

export function createFileIcon(fileName: string): HTMLElement {
  return renderResolvedIcon(resolveFileIcon(fileName), "file-icon");
}

export function createFolderIcon(folderName: string, expanded: boolean): HTMLElement | null {
  if (!activeThemeData) return null;
  const maps = getEffectiveMaps(activeThemeData);
  const hasAnyFolder = Boolean(maps.defaultFolder || maps.defaultFolderExpanded);
  if (!hasAnyFolder) return null;

  const lower = folderName.toLowerCase();
  const key = expanded
    ? (maps.folderNamesExpanded[lower] || maps.folderNames[lower] || maps.defaultFolderExpanded || maps.defaultFolder)
    : (maps.folderNames[lower] || maps.defaultFolder);
  const icon = resolveDefKey(maps.defs, key);
  return icon ? renderResolvedIcon(icon, "file-icon folder-icon") : null;
}

function notifyRefresh(): void {
  for (const cb of refreshCallbacks) {
    try { cb(); } catch { /* ignore */ }
  }
}

export function registerIconRefreshCallback(cb: () => void): void {
  refreshCallbacks.push(cb);
}

export function syncFileIconColorScheme(): void {
  notifyRefresh();
}

export async function refreshIconThemesList(): Promise<IconThemeSummary[]> {
  const { json } = await api("/api/ui/icon-themes");
  if (json.ok && Array.isArray(json.data?.themes)) {
    themesList = json.data.themes;
  }
  return themesList;
}

export async function applyIconTheme(themeId: string, persist = true): Promise<boolean> {
  const { json } = await api(`/api/ui/icon-theme?id=${encodeURIComponent(themeId)}`);
  if (!json.ok || !json.data?.theme) {
    if (themeId !== "vs-seti") {
      return applyIconTheme("vs-seti", persist);
    }
    return false;
  }
  activeThemeId = json.data.meta?.id || themeId;
  activeThemeData = json.data.theme as VsCodeIconThemeData;
  injectFontStyles(activeThemeId, activeThemeData);
  document.body.classList.toggle("icon-theme-hide-arrows", Boolean(activeThemeData.hidesExplorerArrows));
  if (persist) {
    try { localStorage.setItem(STORAGE_THEME_KEY, activeThemeId); } catch { /* ignore */ }
  }
  notifyRefresh();
  return true;
}

function renderThemePickerList(): void {
  const box = $("iconThemeList");
  if (!box) return;
  box.replaceChildren();
  const sampleFiles = ["main.c", "ctrl.cpp", "app.h", "startup.s", "demo.axf"];

  for (const t of themesList) {
    const active = t.id === activeThemeId;
    const srcLabel = t.source === "builtin" ? "内置" : t.source === "vscode" ? "VS Code 扩展" : "自定义导入";
    const row = el("div", { class: active ? "icon-theme-item active" : "icon-theme-item" }, [
      el("button", {
        type: "button",
        class: "icon-theme-select-btn",
        onclick: async () => {
          await applyIconTheme(t.id, true);
          renderThemePickerList();
          logEvent(`File icon theme: ${t.label}`, "ok");
        },
      }, [
        el("span", { class: "icon-theme-name", text: `${active ? "✓ " : ""}${t.label}` }),
        el("span", { class: "muted small", text: `${srcLabel}${t.has_folder_icons ? " · 含文件夹图标" : ""}` }),
      ]),
    ]);
    if (t.removable) {
      row.appendChild(el("button", {
        type: "button",
        class: "btn btn-xs btn-danger",
        text: "移除",
        onclick: async (e: Event) => {
          e.stopPropagation();
          const { json } = await api("/api/ui/icon-themes/remove", {
            method: "POST",
            body: JSON.stringify({ id: t.id }),
          });
          if (json.ok) {
            themesList = json.data?.themes || [];
            if (activeThemeId === t.id) await applyIconTheme("vs-seti", true);
            renderThemePickerList();
          }
        },
      }));
    }
    box.appendChild(row);
  }

  const preview = $("iconThemePreview");
  if (preview) {
    preview.replaceChildren();
    for (const f of sampleFiles) {
      preview.appendChild(el("span", { class: "icon-preview-chip mono small" }, [
        createFileIcon(f),
        f,
      ]));
    }
  }
}

function initDialogEvents(): void {
  if (dialogInitialized) return;
  dialogInitialized = true;

  $("refreshIconThemesBtn")?.addEventListener("click", async () => {
    await refreshIconThemesList();
    renderThemePickerList();
    logEvent(`Discovered ${themesList.length} file icon theme(s).`, "ok");
  });

  $("importIconThemeBtn")?.addEventListener("click", async () => {
    const { json: dlgJson } = await api("/api/dialog/open", {
      method: "POST",
      body: JSON.stringify({ kind: "icon_theme" }),
    });
    if (!dlgJson.ok || dlgJson.data?.cancelled || !dlgJson.data?.path) return;
    const { json } = await api("/api/ui/icon-themes/import", {
      method: "POST",
      body: JSON.stringify({ path: dlgJson.data.path }),
    });
    if (!json.ok) {
      $("iconThemeStatus").textContent = `导入失败: ${json.error?.message || "invalid theme"}`;
      return;
    }
    themesList = json.data?.themes || themesList;
    const firstId = json.data?.imported_ids?.[0];
    if (firstId) await applyIconTheme(firstId, true);
    renderThemePickerList();
    $("iconThemeStatus").textContent = `已导入并应用 ${firstId || "自定义图标主题"}`;
  });

  $("saveIconOverridesBtn")?.addEventListener("click", () => {
    const raw = ($("iconOverridesInput")?.value || "{}").trim();
    try {
      const parsed = JSON.parse(raw);
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
        throw new Error("必须是 JSON 对象，例如 { \"uvprojx\": \"xml\" }");
      }
      overrides = {};
      for (const [k, v] of Object.entries(parsed)) {
        if (typeof v === "string" && v.trim()) overrides[k.toLowerCase()] = v.trim();
      }
      localStorage.setItem(STORAGE_OVERRIDES_KEY, JSON.stringify(overrides));
      notifyRefresh();
      renderThemePickerList();
      $("iconThemeStatus").textContent = "已保存并应用自定义图标覆盖。";
    } catch (e: any) {
      $("iconThemeStatus").textContent = `JSON 无效: ${e?.message || e}`;
    }
  });

  $("resetIconOverridesBtn")?.addEventListener("click", () => {
    overrides = {};
    try { localStorage.removeItem(STORAGE_OVERRIDES_KEY); } catch { /* ignore */ }
    if ($("iconOverridesInput")) $("iconOverridesInput").value = "{}";
    notifyRefresh();
    renderThemePickerList();
    $("iconThemeStatus").textContent = "已清空自定义覆盖。";
  });
}

export async function openIconThemeDialog(): Promise<void> {
  initDialogEvents();
  await refreshIconThemesList();
  renderThemePickerList();
  if ($("iconOverridesInput")) {
    $("iconOverridesInput").value = JSON.stringify(overrides, null, 2);
  }
  if ($("iconThemeStatus")) $("iconThemeStatus").textContent = "";
  ($("iconThemeDialog") as HTMLDialogElement)?.showModal();
}

export async function initFileIcons(): Promise<void> {
  initDialogEvents();
  overrides = loadSavedOverrides();
  try {
    activeThemeId = localStorage.getItem(STORAGE_THEME_KEY) || "vs-seti";
  } catch {
    activeThemeId = "vs-seti";
  }
  await refreshIconThemesList();
  await applyIconTheme(activeThemeId, false);
}

export function getIconApi() {
  return {
    getActiveThemeId: () => activeThemeId,
    listThemes: () => [...themesList],
    applyTheme: applyIconTheme,
    openDialog: openIconThemeDialog,
    resolveFileIcon,
    createFileIcon,
    createFolderIcon,
  };
}
