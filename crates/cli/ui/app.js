(() => {
  // src/core/state.ts
  var DEFAULT_RUN_CONFIG = {
    probe_serial: "",
    chip: "",
    elf_path: "",
    whitelist_path: "",
    debug_mode: "live",
    reset_on_connect: true,
    flash_backend: "probe_rs",
    flash_clock_khz: 5e3,
    flash_erase_mode: "erase_sectors",
    flash_preverify: false,
    flash_verify: true,
    flash_reset_and_run: true,
    flash_flm: "",
    flash_dbgconf: "",
    flash_dbgconf_stop: false
  };
  function loadSavedRunConfig() {
    try {
      const raw = localStorage.getItem("mcu-ide-run-config");
      if (!raw) return { ...DEFAULT_RUN_CONFIG };
      const parsed = JSON.parse(raw);
      const mode = parsed?.debug_mode === "halt" ? "halt" : "live";
      return {
        ...DEFAULT_RUN_CONFIG,
        ...parsed,
        whitelist_path: "",
        debug_mode: mode,
        reset_on_connect: parsed?.reset_on_connect !== false,
        flash_backend: parsed?.flash_backend === "uv4" ? "uv4" : "probe_rs",
        flash_clock_khz: Number(parsed?.flash_clock_khz) || 5e3
      };
    } catch {
      return { ...DEFAULT_RUN_CONFIG };
    }
  }
  function saveRunConfig() {
    try {
      state.runConfig.debug_mode = state.debugStartMode;
      localStorage.setItem(
        "mcu-ide-run-config",
        JSON.stringify({ ...state.runConfig, whitelist_path: "" })
      );
    } catch {
    }
  }
  var initialRunConfig = loadSavedRunConfig();
  var PALETTE = [
    "#4f9cff",
    "#4ec9b0",
    "#dcdcaa",
    "#f48771",
    "#c586c0",
    "#38bdf8",
    "#fb923c",
    "#a3e635"
  ];
  function loadSavedBreakpoints() {
    try {
      const raw = localStorage.getItem("mcu-ide-breakpoints");
      if (!raw) return /* @__PURE__ */ new Map();
      const obj = JSON.parse(raw);
      const map = /* @__PURE__ */ new Map();
      for (const [k, arr] of Object.entries(obj || {})) {
        if (Array.isArray(arr) && arr.length) {
          map.set(k, new Set(arr.filter((n) => Number.isInteger(n) && n > 0)));
        }
      }
      return map;
    } catch {
      return /* @__PURE__ */ new Map();
    }
  }
  function saveBreakpointsToStorage() {
    try {
      const obj = {};
      for (const [k, set] of state.sourceBreakpoints.entries()) {
        if (set.size) obj[k] = Array.from(set).sort((a, b) => a - b);
      }
      localStorage.setItem("mcu-ide-breakpoints", JSON.stringify(obj));
    } catch {
    }
  }
  function loadSavedBreakpointConfigs() {
    try {
      const raw = localStorage.getItem("mcu-ide-breakpoint-configs");
      if (!raw) return [];
      const arr = JSON.parse(raw);
      return Array.isArray(arr) ? arr : [];
    } catch {
      return [];
    }
  }
  function saveBreakpointConfigsToStorage() {
    try {
      localStorage.setItem("mcu-ide-breakpoint-configs", JSON.stringify(state.breakpointConfigs || []));
    } catch {
    }
  }
  var state = {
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
    trustedProjects: /* @__PURE__ */ new Set(),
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
    expandedFrames: /* @__PURE__ */ new Set([0]),
    editingWatch: null,
    periodicWindowUpdate: (() => {
      try {
        return localStorage.getItem("mcu-ide-periodic-update") === "true";
      } catch {
        return false;
      }
    })(),
    periodicDebugTimer: null,
    prevRegisters: null,
    prevMemoryDump: null,
    boundBreakpoints: [],
    debugStartMode: initialRunConfig.debug_mode,
    runConfig: initialRunConfig,
    availableProbes: []
  };
  function parseHexOpt(s) {
    if (!s) return void 0;
    const t2 = s.trim();
    if (!t2) return void 0;
    const n = Number.parseInt(t2, t2.toLowerCase().startsWith("0x") ? 16 : 10);
    return Number.isFinite(n) && n >= 0 ? n : void 0;
  }
  function resolveEffectiveRunConfig() {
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
      flash_clock_khz: Number(cfg.flash_clock_khz) || Number(d?.max_clock_khz) || 5e3,
      flash_erase_mode: cfg.flash_erase_mode || f?.erase_mode || "erase_sectors",
      flash_preverify: Boolean(cfg.flash_preverify),
      flash_verify: cfg.flash_verify !== false,
      flash_reset_and_run: cfg.flash_reset_and_run !== false,
      flash_flm: flm,
      flash_dbgconf: dbgconf,
      flash_dbgconf_stop: Boolean(cfg.flash_dbgconf_stop || p?.stop_on_error),
      ram_start: parseHexOpt(f?.ram_start),
      ram_size: parseHexOpt(f?.ram_size),
      protocol: d?.port || void 0
    };
  }
  var $ = (id) => document.getElementById(id);
  function el(tag, props = {}, children = []) {
    const node = document.createElement(tag);
    for (const [k, v] of Object.entries(props)) {
      if (k === "text") node.textContent = v;
      else if (k === "class") node.className = v;
      else if (k.startsWith("on") && typeof v === "function") node.addEventListener(k.slice(2), v);
      else if (v !== void 0 && v !== null) node.setAttribute(k, String(v));
    }
    for (const c of children) {
      if (typeof c === "string") node.appendChild(document.createTextNode(c));
      else if (c) node.appendChild(c);
    }
    return node;
  }
  function tsNow() {
    return (/* @__PURE__ */ new Date()).toLocaleTimeString();
  }
  function logEvent(msg, level = "info") {
    const box = $("eventLog");
    if (!box) return;
    const cls = level === "error" ? "sev-error" : level === "ok" ? "sev-ok" : "";
    box.appendChild(el("div", { class: cls, text: `[${tsNow()}] ${msg}` }));
    box.scrollTop = box.scrollHeight;
  }
  function setBottomPanelOpen(open) {
    document.body.dataset.panelOpen = open ? "true" : "false";
    const btn = $("statusPanelBtn");
    if (btn) btn.setAttribute("aria-pressed", open ? "true" : "false");
  }
  function activateTab(id) {
    const btn = $(id);
    if (btn) btn.click();
  }
  function openOutputPanel() {
    setBottomPanelOpen(true);
    activateTab("btab-output");
  }
  function appendOutputLine(text) {
    const box = $("rawBuildLog");
    if (!box) return;
    box.textContent += (box.textContent && !box.textContent.endsWith("\n") ? "\n" : "") + text + "\n";
    box.scrollTop = box.scrollHeight;
  }
  function setOutputText(text) {
    const box = $("rawBuildLog");
    if (!box) return;
    box.textContent = text;
    box.scrollTop = box.scrollHeight;
  }
  var STUDIO_TOKEN = document.querySelector('meta[name="mcu-studio-token"]')?.content || "";
  async function api(url, opts = {}) {
    const headers = {};
    if (opts.body) headers["Content-Type"] = "application/json";
    if (STUDIO_TOKEN) headers["X-Studio-Token"] = STUDIO_TOKEN;
    const res = await fetch(url, {
      ...opts,
      headers: { ...headers, ...opts.headers || {} }
    });
    const text = await res.text();
    let json;
    try {
      json = JSON.parse(text);
    } catch {
      json = { ok: false, error: { message: text } };
    }
    return { status: res.status, json };
  }
  function displayPath(p) {
    return (p || "").replace(/^(?:\\\\\?\\|\/\/\?\/)/, "");
  }
  function normalizePathKey(p) {
    const cleaned = displayPath(p).replace(/\//g, "\\");
    const parts = cleaned.split("\\");
    const resolved = [];
    for (let i = 0; i < parts.length; i++) {
      const seg = parts[i];
      if (!seg || seg === ".") {
        if (i === 0 && /^[a-zA-Z]:$/.test(seg)) resolved.push(seg);
        continue;
      }
      if (seg === "..") {
        if (resolved.length > 1 || resolved.length === 1 && !/^[a-zA-Z]:$/.test(resolved[0])) {
          resolved.pop();
        }
        continue;
      }
      resolved.push(seg);
    }
    return resolved.join("\\").toLowerCase();
  }
  function updateNavButtons() {
    const back = $("navBackBtn");
    const fwd = $("navFwdBtn");
    if (back) back.disabled = state.navBack.length === 0;
    if (fwd) fwd.disabled = state.navForward.length === 0;
  }
  function pushNavHistory(path, line) {
    if (!path) return;
    const key = normalizePathKey(path);
    const top = state.navBack.at(-1);
    if (top && normalizePathKey(top.path) === key && top.line === line) return;
    state.navBack.push({ path: displayPath(path), line: line || 1 });
    if (state.navBack.length > 50) state.navBack.shift();
    state.navForward = [];
    updateNavButtons();
  }
  function fmtBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${bytes} B`;
  }

  // src/core/fileIcons.ts
  var STORAGE_THEME_KEY = "mcu-ide-icon-theme";
  var STORAGE_OVERRIDES_KEY = "mcu-ide-icon-overrides";
  var themesList = [];
  var activeThemeId = "vs-seti";
  var activeThemeData = null;
  var overrides = {};
  var fontFamilyMap = /* @__PURE__ */ new Map();
  var defaultFontId = "";
  var refreshCallbacks = [];
  var dialogInitialized = false;
  function loadSavedOverrides() {
    try {
      const raw = localStorage.getItem(STORAGE_OVERRIDES_KEY);
      if (!raw) return {};
      const parsed = JSON.parse(raw);
      if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
      const clean = {};
      for (const [k, v] of Object.entries(parsed)) {
        if (typeof v === "string" && v.trim()) clean[k.toLowerCase()] = v.trim();
      }
      return clean;
    } catch {
      return {};
    }
  }
  function isLightMode() {
    const attr = document.documentElement.getAttribute("data-theme");
    if (attr === "light") return true;
    if (attr === "dark") return false;
    return Boolean(window.matchMedia?.("(prefers-color-scheme: light)")?.matches);
  }
  function sanitizeFontFamily(themeId, fontId) {
    return `mcu-icon-${themeId}-${fontId}`.replace(/[^a-zA-Z0-9_-]/g, "_");
  }
  function decodeFontCharacter(raw) {
    if (!raw) return "";
    if (raw.startsWith("\\")) {
      const hex = raw.slice(1).trim();
      const cp = Number.parseInt(hex, 16);
      if (Number.isFinite(cp) && cp >= 0 && cp <= 1114111) {
        return String.fromCodePoint(cp);
      }
    }
    return raw;
  }
  function injectFontStyles(themeId, theme) {
    fontFamilyMap = /* @__PURE__ */ new Map();
    defaultFontId = "";
    const cssLines = [];
    for (const f of theme.fonts || []) {
      if (!f.id || !f.src?.length) continue;
      const family = sanitizeFontFamily(themeId, f.id);
      const srcList = f.src.map((s) => {
        const fmt = s.format ? ` format("${s.format}")` : "";
        return `url("${s.path}")${fmt}`;
      }).join(", ");
      cssLines.push(
        `@font-face { font-family: "${family}"; src: ${srcList}; font-weight: ${f.weight || "normal"}; font-style: ${f.style || "normal"}; font-display: block; }`
      );
      fontFamilyMap.set(f.id, { family, size: f.size });
      if (!defaultFontId) defaultFontId = f.id;
    }
    let styleEl = document.getElementById("mcuIconThemeStyle");
    if (!styleEl) {
      styleEl = document.createElement("style");
      styleEl.id = "mcuIconThemeStyle";
      document.head.appendChild(styleEl);
    }
    styleEl.textContent = cssLines.join("\n");
  }
  function detectVsCodeLanguageId(fileName) {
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
  function getEffectiveMaps(theme) {
    const light = isLightMode() ? theme.light : void 0;
    return {
      defs: { ...theme.iconDefinitions || {}, ...light?.iconDefinitions || {} },
      fileNames: { ...theme.fileNames || {}, ...light?.fileNames || {} },
      fileExtensions: { ...theme.fileExtensions || {}, ...light?.fileExtensions || {} },
      folderNames: { ...theme.folderNames || {}, ...light?.folderNames || {} },
      folderNamesExpanded: { ...theme.folderNamesExpanded || {}, ...light?.folderNamesExpanded || {} },
      languageIds: { ...theme.languageIds || {}, ...light?.languageIds || {} },
      defaultFile: light?.file || theme.file,
      defaultFolder: light?.folder || theme.folder,
      defaultFolderExpanded: light?.folderExpanded || theme.folderExpanded
    };
  }
  function resolveDefKey(defs, key) {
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
        fontSize: def.fontSize || fMeta?.size
      };
    }
    return null;
  }
  function lookupFileKey(nameLower, maps) {
    if (maps.fileNames[nameLower]) return maps.fileNames[nameLower];
    for (const [k, v] of Object.entries(maps.fileNames)) {
      if (k.toLowerCase() === nameLower) return v;
    }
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
  function resolveFileIcon(fileName) {
    if (!activeThemeData) return null;
    const base = (fileName.split(/[\\/]/).pop() || fileName).toLowerCase();
    const maps = getEffectiveMaps(activeThemeData);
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
  function renderResolvedIcon(icon, cls = "file-icon") {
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
  function createFileIcon(fileName) {
    return renderResolvedIcon(resolveFileIcon(fileName), "file-icon");
  }
  function createFolderIcon(folderName, expanded) {
    if (!activeThemeData) return null;
    const maps = getEffectiveMaps(activeThemeData);
    const hasAnyFolder = Boolean(maps.defaultFolder || maps.defaultFolderExpanded);
    if (!hasAnyFolder) return null;
    const lower = folderName.toLowerCase();
    const key = expanded ? maps.folderNamesExpanded[lower] || maps.folderNames[lower] || maps.defaultFolderExpanded || maps.defaultFolder : maps.folderNames[lower] || maps.defaultFolder;
    const icon = resolveDefKey(maps.defs, key);
    return icon ? renderResolvedIcon(icon, "file-icon folder-icon") : null;
  }
  function notifyRefresh() {
    for (const cb of refreshCallbacks) {
      try {
        cb();
      } catch {
      }
    }
  }
  function registerIconRefreshCallback(cb) {
    refreshCallbacks.push(cb);
  }
  function syncFileIconColorScheme() {
    notifyRefresh();
  }
  async function refreshIconThemesList() {
    const { json } = await api("/api/ui/icon-themes");
    if (json.ok && Array.isArray(json.data?.themes)) {
      themesList = json.data.themes;
    }
    return themesList;
  }
  async function applyIconTheme(themeId, persist = true) {
    const { json } = await api(`/api/ui/icon-theme?id=${encodeURIComponent(themeId)}`);
    if (!json.ok || !json.data?.theme) {
      if (themeId !== "vs-seti") {
        return applyIconTheme("vs-seti", persist);
      }
      return false;
    }
    activeThemeId = json.data.meta?.id || themeId;
    activeThemeData = json.data.theme;
    injectFontStyles(activeThemeId, activeThemeData);
    document.body.classList.toggle("icon-theme-hide-arrows", Boolean(activeThemeData.hidesExplorerArrows));
    if (persist) {
      try {
        localStorage.setItem(STORAGE_THEME_KEY, activeThemeId);
      } catch {
      }
    }
    notifyRefresh();
    return true;
  }
  function renderThemePickerList() {
    const box = $("iconThemeList");
    if (!box) return;
    box.replaceChildren();
    const sampleFiles = ["main.c", "ctrl.cpp", "app.h", "startup.s", "demo.axf"];
    for (const t2 of themesList) {
      const active = t2.id === activeThemeId;
      const srcLabel = t2.source === "builtin" ? "\u5185\u7F6E" : t2.source === "vscode" ? "VS Code \u6269\u5C55" : "\u81EA\u5B9A\u4E49\u5BFC\u5165";
      const row = el("div", { class: active ? "icon-theme-item active" : "icon-theme-item" }, [
        el("button", {
          type: "button",
          class: "icon-theme-select-btn",
          onclick: async () => {
            await applyIconTheme(t2.id, true);
            renderThemePickerList();
            logEvent(`File icon theme: ${t2.label}`, "ok");
          }
        }, [
          el("span", { class: "icon-theme-name", text: `${active ? "\u2713 " : ""}${t2.label}` }),
          el("span", { class: "muted small", text: `${srcLabel}${t2.has_folder_icons ? " \xB7 \u542B\u6587\u4EF6\u5939\u56FE\u6807" : ""}` })
        ])
      ]);
      if (t2.removable) {
        row.appendChild(el("button", {
          type: "button",
          class: "btn btn-xs btn-danger",
          text: "\u79FB\u9664",
          onclick: async (e) => {
            e.stopPropagation();
            const { json } = await api("/api/ui/icon-themes/remove", {
              method: "POST",
              body: JSON.stringify({ id: t2.id })
            });
            if (json.ok) {
              themesList = json.data?.themes || [];
              if (activeThemeId === t2.id) await applyIconTheme("vs-seti", true);
              renderThemePickerList();
            }
          }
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
          f
        ]));
      }
    }
  }
  function initDialogEvents() {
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
        body: JSON.stringify({ kind: "icon_theme" })
      });
      if (!dlgJson.ok || dlgJson.data?.cancelled || !dlgJson.data?.path) return;
      const { json } = await api("/api/ui/icon-themes/import", {
        method: "POST",
        body: JSON.stringify({ path: dlgJson.data.path })
      });
      if (!json.ok) {
        $("iconThemeStatus").textContent = `\u5BFC\u5165\u5931\u8D25: ${json.error?.message || "invalid theme"}`;
        return;
      }
      themesList = json.data?.themes || themesList;
      const firstId = json.data?.imported_ids?.[0];
      if (firstId) await applyIconTheme(firstId, true);
      renderThemePickerList();
      $("iconThemeStatus").textContent = `\u5DF2\u5BFC\u5165\u5E76\u5E94\u7528 ${firstId || "\u81EA\u5B9A\u4E49\u56FE\u6807\u4E3B\u9898"}`;
    });
    $("saveIconOverridesBtn")?.addEventListener("click", () => {
      const raw = ($("iconOverridesInput")?.value || "{}").trim();
      try {
        const parsed = JSON.parse(raw);
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
          throw new Error('\u5FC5\u987B\u662F JSON \u5BF9\u8C61\uFF0C\u4F8B\u5982 { "uvprojx": "xml" }');
        }
        overrides = {};
        for (const [k, v] of Object.entries(parsed)) {
          if (typeof v === "string" && v.trim()) overrides[k.toLowerCase()] = v.trim();
        }
        localStorage.setItem(STORAGE_OVERRIDES_KEY, JSON.stringify(overrides));
        notifyRefresh();
        renderThemePickerList();
        $("iconThemeStatus").textContent = "\u5DF2\u4FDD\u5B58\u5E76\u5E94\u7528\u81EA\u5B9A\u4E49\u56FE\u6807\u8986\u76D6\u3002";
      } catch (e) {
        $("iconThemeStatus").textContent = `JSON \u65E0\u6548: ${e?.message || e}`;
      }
    });
    $("resetIconOverridesBtn")?.addEventListener("click", () => {
      overrides = {};
      try {
        localStorage.removeItem(STORAGE_OVERRIDES_KEY);
      } catch {
      }
      if ($("iconOverridesInput")) $("iconOverridesInput").value = "{}";
      notifyRefresh();
      renderThemePickerList();
      $("iconThemeStatus").textContent = "\u5DF2\u6E05\u7A7A\u81EA\u5B9A\u4E49\u8986\u76D6\u3002";
    });
  }
  async function openIconThemeDialog() {
    initDialogEvents();
    await refreshIconThemesList();
    renderThemePickerList();
    if ($("iconOverridesInput")) {
      $("iconOverridesInput").value = JSON.stringify(overrides, null, 2);
    }
    if ($("iconThemeStatus")) $("iconThemeStatus").textContent = "";
    $("iconThemeDialog")?.showModal();
  }
  async function initFileIcons() {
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
  function getIconApi() {
    return {
      getActiveThemeId: () => activeThemeId,
      listThemes: () => [...themesList],
      applyTheme: applyIconTheme,
      openDialog: openIconThemeDialog,
      resolveFileIcon,
      createFileIcon,
      createFolderIcon
    };
  }

  // src/core/i18n.ts
  var STORAGE_KEY = "mcu-ide-locale";
  var PAIRS = [
    // Top Menubar Triggers
    ["File", "\u6587\u4EF6", "File"],
    ["Edit", "\u7F16\u8F91", "Edit"],
    ["View", "\u89C6\u56FE", "View"],
    ["Project", "\u5DE5\u7A0B", "Project"],
    ["Flash", "\u70E7\u5F55", "Flash"],
    ["Debug", "\u8C03\u8BD5", "Debug"],
    ["Peripherals", "\u5916\u8BBE", "Peripherals"],
    ["Tools", "\u5DE5\u5177", "Tools"],
    ["Git", "Git", "Git"],
    ["Window", "\u7A97\u53E3", "Window"],
    ["Help", "\u5E2E\u52A9", "Help"],
    // File Menu
    ["New File\u2026", "\u65B0\u5EFA\u6587\u4EF6\u2026", "New File\u2026"],
    ["Open Project\u2026", "\u6253\u5F00\u5DE5\u7A0B\u2026", "Open Project\u2026"],
    ["Open File\u2026", "\u6253\u5F00\u6587\u4EF6\u2026", "Open File\u2026"],
    ["Save", "\u4FDD\u5B58", "Save"],
    ["Save All", "\u5168\u90E8\u4FDD\u5B58", "Save All"],
    ["Close Current Tab", "\u5173\u95ED\u5F53\u524D\u6807\u7B7E\u9875", "Close Current Tab"],
    ["Close All Tabs", "\u5173\u95ED\u6240\u6709\u6807\u7B7E\u9875", "Close All Tabs"],
    ["Export Live CSV\u2026", "\u5BFC\u51FA\u5B9E\u65F6 CSV\u2026", "Export Live CSV\u2026"],
    // Edit Menu
    ["Find\u2026", "\u67E5\u627E\u2026", "Find\u2026"],
    ["Replace\u2026", "\u66FF\u6362\u2026", "Replace\u2026"],
    ["Find in Files\u2026", "\u5728\u6587\u4EF6\u4E2D\u67E5\u627E\u2026", "Find in Files\u2026"],
    ["Go to Line\u2026", "\u8DF3\u8F6C\u5230\u884C\u2026", "Go to Line\u2026"],
    ["Go to Definition", "\u8DF3\u8F6C\u5230\u5B9A\u4E49", "Go to Definition"],
    ["Go to Definition / Header", "\u8DF3\u8F6C\u5230\u5B9A\u4E49 / \u5934\u6587\u4EF6", "Go to Definition / Header"],
    ["Go to Symbol in File\u2026", "\u8DF3\u8F6C\u5230\u6587\u4EF6\u7B26\u53F7\u2026", "Go to Symbol in File\u2026"],
    ["Navigate Back", "\u540E\u9000", "Navigate Back"],
    ["Navigate Forward", "\u524D\u8FDB", "Navigate Forward"],
    // View Menu
    ["Project Explorer", "\u5DE5\u7A0B\u8D44\u6E90\u7BA1\u7406\u5668", "Project Explorer"],
    ["Toggle Side Bar", "\u5207\u6362\u4FA7\u8FB9\u680F", "Toggle Side Bar"],
    ["Toggle Primary Side Bar", "\u5207\u6362\u4E3B\u4FA7\u8FB9\u680F", "Toggle Primary Side Bar"],
    ["Symbols (ELF/AXF)", "\u7B26\u53F7\u6D4F\u89C8\u5668 (ELF/AXF)", "Symbols (ELF/AXF)"],
    ["Peripheral Registers (SVD)", "\u5916\u8BBE\u5BC4\u5B58\u5668 (SVD)", "Peripheral Registers (SVD)"],
    ["Git Source Control", "Git \u6E90\u4EE3\u7801\u7BA1\u7406", "Git Source Control"],
    ["CMSIS Packs / RTE", "CMSIS \u8F6F\u4EF6\u5305 / RTE", "CMSIS Packs / RTE"],
    ["Build Output", "\u6784\u5EFA\u8F93\u51FA", "Build Output"],
    ["Terminal (PowerShell / CMD)", "\u7EC8\u7AEF (PowerShell / CMD)", "Terminal (PowerShell / CMD)"],
    ["Call Stack Window", "\u8C03\u7528\u6808\u7A97\u53E3", "Call Stack Window"],
    ["SWO/ITM Trace", "SWO/ITM \u8DDF\u8E2A", "SWO/ITM Trace"],
    ["Problems (\u95EE\u9898)", "\u95EE\u9898", "Problems"],
    ["Periodic Window Update", "\u5468\u671F\u5237\u65B0\u8C03\u8BD5\u7A97\u53E3", "Periodic Window Update"],
    ["\u2713 Periodic Window Update", "\u2713 \u5468\u671F\u5237\u65B0\u8C03\u8BD5\u7A97\u53E3", "\u2713 Periodic Window Update"],
    ["Toggle Bottom Panel", "\u5207\u6362\u5E95\u90E8\u9762\u677F", "Toggle Bottom Panel"],
    ["File Icon Theme (\u6587\u4EF6\u56FE\u6807\u4E3B\u9898)\u2026", "\u6587\u4EF6\u56FE\u6807\u4E3B\u9898\u2026", "File Icon Theme\u2026"],
    ["Toggle Dark / Light Theme", "\u5207\u6362\u660E\u6697\u4E3B\u9898", "Toggle Dark / Light Theme"],
    ["Switch Language (\u4E2D / EN)", "\u5207\u6362\u8BED\u8A00\uFF1A\u82F1\u6587 (EN)", "Switch Language: Chinese (\u4E2D)"],
    // Project Menu
    ["Options for Target\u2026", "\u76EE\u6807\u9009\u9879\u2026", "Options for Target\u2026"],
    ["Target Driver Setup\u2026", "\u8C03\u8BD5\u9A71\u52A8\u8BBE\u7F6E\u2026", "Target Driver Setup\u2026"],
    ["New Project Group\u2026", "\u65B0\u5EFA\u5DE5\u7A0B\u7EC4\u2026", "New Project Group\u2026"],
    ["Add File to Group\u2026", "\u6DFB\u52A0\u6587\u4EF6\u5230\u7EC4\u2026", "Add File to Group\u2026"],
    ["Migrate Keil \u2192 CMake\u2026", "Keil \u8FC1\u79FB\u81F3 CMake\u2026", "Migrate Keil \u2192 CMake\u2026"],
    ["Build Target", "\u6784\u5EFA\u76EE\u6807", "Build Target"],
    ["Rebuild All Target Files", "\u91CD\u65B0\u6784\u5EFA\u5168\u90E8", "Rebuild All Target Files"],
    ["Clean Targets", "\u6E05\u7406\u76EE\u6807\u4EA7\u7269", "Clean Targets"],
    ["Stop Build", "\u7EC8\u6B62\u6784\u5EFA", "Stop Build"],
    ["Rebuild C/C++ Index", "\u91CD\u5EFA C/C++ \u7D22\u5F15", "Rebuild C/C++ Index"],
    ["Generate compile_commands.json", "\u751F\u6210 compile_commands.json", "Generate compile_commands.json"],
    // Flash Menu
    ["Download (\u70E7\u5F55\u4E0B\u8F7D)\u2026", "\u4E0B\u8F7D\u70E7\u5F55\u2026", "Download\u2026"],
    ["Download Plan (Read-Only)\u2026", "\u4E0B\u8F7D\u8BA1\u5212\uFF08\u53EA\u8BFB\uFF09\u2026", "Download Plan (Read-Only)\u2026"],
    ["Erase Flash (\u64E6\u9664\u82AF\u7247)\u2026", "\u64E6\u9664 Flash\u2026", "Erase Flash\u2026"],
    ["Configure Flash Tools\u2026", "\u914D\u7F6E\u70E7\u5F55\u5DE5\u5177\u2026", "Configure Flash Tools\u2026"],
    // Debug Menu
    ["Start / Stop Live Debug", "\u5F00\u59CB / \u505C\u6B62\u8C03\u8BD5", "Start / Stop Live Debug"],
    ["Halt Core (\u6682\u505C)", "\u6682\u505C\u6838\u5FC3", "Halt Core"],
    ["Reset CPU (\u91CD\u7F6E\u5E76\u505C\u6838)", "\u590D\u4F4D\u5E76\u505C\u6838", "Reset CPU (Halt)"],
    ["Reset & Run (\u91CD\u7F6E\u5E76\u8FD0\u884C)", "\u590D\u4F4D\u5E76\u8FD0\u884C", "Reset & Run"],
    ["Run / Continue (\u7EE7\u7EED)", "\u8FD0\u884C / \u7EE7\u7EED", "Run / Continue"],
    ["Step Over (\u5355\u6B65\u8DF3\u8FC7)", "\u5355\u6B65\u8DF3\u8FC7", "Step Over"],
    ["Step Into (\u5355\u6B65\u8DF3\u5165)", "\u5355\u6B65\u8DF3\u5165", "Step Into"],
    ["Step Out (\u5355\u6B65\u8DF3\u51FA)", "\u5355\u6B65\u8DF3\u51FA", "Step Out"],
    ["Run to Cursor Line (\u8FD0\u884C\u5230\u5149\u6807\u884C)", "\u8FD0\u884C\u5230\u5149\u6807\u884C", "Run to Cursor Line"],
    ["Step Instruction (\u6C47\u7F16\u5355\u6B65)", "\u6C47\u7F16\u5355\u6B65", "Step Instruction"],
    ["Toggle Breakpoint", "\u5207\u6362\u65AD\u70B9", "Toggle Breakpoint"],
    ["Breakpoints\u2026", "\u6761\u4EF6\u65AD\u70B9\u4E0E\u89C2\u5BDF\u70B9\u2026", "Breakpoints\u2026"],
    ["Call Stack & Locals", "\u8C03\u7528\u6808\u4E0E\u5C40\u90E8\u53D8\u91CF", "Call Stack & Locals"],
    ["Disassembly Window (\u53CD\u6C47\u7F16)", "\u53CD\u6C47\u7F16\u7A97\u53E3", "Disassembly Window"],
    ["Memory Window (\u5185\u5B58)", "\u5185\u5B58\u7A97\u53E3", "Memory Window"],
    // Peripherals / Tools / Git / Window / Help Menus
    ["System Viewer (CMSIS-SVD)", "\u7CFB\u7EDF\u5916\u8BBE\u89C6\u56FE (CMSIS-SVD)", "System Viewer (CMSIS-SVD)"],
    ["Refresh SVD Registers", "\u5237\u65B0 SVD \u5BC4\u5B58\u5668", "Refresh SVD Registers"],
    ["New PowerShell Terminal", "\u65B0\u5EFA PowerShell \u7EC8\u7AEF", "New PowerShell Terminal"],
    ["New CMD Terminal", "\u65B0\u5EFA CMD \u7EC8\u7AEF", "New CMD Terminal"],
    ["Split Active Terminal", "\u62C6\u5206\u5F53\u524D\u7EC8\u7AEF", "Split Active Terminal"],
    ["Command Palette\u2026", "\u547D\u4EE4\u9762\u677F\u2026", "Command Palette\u2026"],
    ["Quick Open File / Symbol\u2026", "\u5FEB\u901F\u6253\u5F00\u6587\u4EF6 / \u7B26\u53F7\u2026", "Quick Open File / Symbol\u2026"],
    ["MCP Authorization Queue", "MCP \u6388\u6743\u961F\u5217", "MCP Authorization Queue"],
    ["Refresh USB Probes", "\u5237\u65B0 USB \u63A2\u9488", "Refresh USB Probes"],
    ["Source Control", "\u6E90\u4EE3\u7801\u7BA1\u7406", "Source Control"],
    ["New Branch\u2026", "\u65B0\u5EFA\u5206\u652F\u2026", "New Branch\u2026"],
    ["Reset Panel Layout", "\u91CD\u7F6E\u9762\u677F\u5E03\u5C40", "Reset Panel Layout"],
    ["Close All Editor Tabs", "\u5173\u95ED\u6240\u6709\u7F16\u8F91\u6807\u7B7E", "Close All Editor Tabs"],
    ["Focus Editor", "\u805A\u7126\u7F16\u8F91\u5668", "Focus Editor"],
    ["Focus Terminal", "\u805A\u7126\u7EC8\u7AEF", "Focus Terminal"],
    ["Doctor / Environment Info", "\u73AF\u5883\u8BCA\u65AD\u4FE1\u606F", "Doctor / Environment Info"],
    ["Keyboard Shortcuts", "\u5FEB\u6377\u952E\u5217\u8868", "Keyboard Shortcuts"],
    ["About Rust MCU Studio", "\u5173\u4E8E Rust MCU Studio", "About Rust MCU Studio"],
    // Topbar & Debug Controls
    ["\u6587\u4EF6\u4E0E\u4F1A\u8BDD", "\u6587\u4EF6\u4E0E\u4F1A\u8BDD", "File & Session"],
    ["\u5DE5\u7A0B\u4E0E\u6784\u5EFA", "\u5DE5\u7A0B\u4E0E\u6784\u5EFA", "Project & Build"],
    ["\u8C03\u8BD5\u63A7\u5236", "\u8C03\u8BD5\u63A7\u5236", "Debug Controls"],
    ["\u4E3B\u83DC\u5355", "\u4E3B\u83DC\u5355", "Main Menu"],
    ["\u4FA7\u680F\u5207\u6362", "\u4FA7\u680F\u5207\u6362", "Activity Bar"],
    ["\u65B0\u5EFA\u6587\u4EF6", "\u65B0\u5EFA\u6587\u4EF6", "New File"],
    ["\u6253\u5F00\u5DE5\u7A0B", "\u6253\u5F00\u5DE5\u7A0B", "Open Project"],
    ["\u4FDD\u5B58", "\u4FDD\u5B58", "Save"],
    ["\u4FDD\u5B58 (Ctrl+S)", "\u4FDD\u5B58 (Ctrl+S)", "Save (Ctrl+S)"],
    ["\u5168\u90E8\u4FDD\u5B58", "\u5168\u90E8\u4FDD\u5B58", "Save All"],
    ["\u540E\u9000 (Alt+\u2190)", "\u540E\u9000 (Alt+\u2190)", "Back (Alt+\u2190)"],
    ["\u524D\u8FDB (Alt+\u2192)", "\u524D\u8FDB (Alt+\u2192)", "Forward (Alt+\u2192)"],
    ["\u67E5\u627E (Ctrl+F)", "\u67E5\u627E (Ctrl+F)", "Find (Ctrl+F)"],
    ["\u5FEB\u901F\u6253\u5F00 (Ctrl+P)", "\u5FEB\u901F\u6253\u5F00 (Ctrl+P)", "Quick Open (Ctrl+P)"],
    ["\u547D\u4EE4", "\u547D\u4EE4", "Commands"],
    ["\u5F00\u59CB\u8C03\u8BD5", "\u5F00\u59CB\u8C03\u8BD5", "Start Debug"],
    ["\u9000\u51FA\u8C03\u8BD5", "\u9000\u51FA\u8C03\u8BD5", "Stop Debug"],
    ["\u4E0D\u505C\u673A\u8C03\u8BD5", "\u4E0D\u505C\u673A\u8C03\u8BD5", "Live Debug"],
    ["\u505C\u673A\u8C03\u8BD5", "\u505C\u673A\u8C03\u8BD5", "Halt Debug"],
    ["\u5F00\u59CB\u8C03\u8BD5 - \u4E0D\u505C\u673A\u8C03\u8BD5 (Ctrl+F5)", "\u5F00\u59CB\u8C03\u8BD5 - \u4E0D\u505C\u673A\u8C03\u8BD5 (Ctrl+F5)", "Start Live Debug (Ctrl+F5)"],
    ["\u9009\u62E9\u8C03\u8BD5\u542F\u52A8\u6A21\u5F0F", "\u9009\u62E9\u8C03\u8BD5\u542F\u52A8\u6A21\u5F0F", "Select Debug Mode"],
    ["\u8C03\u8BD5\u542F\u52A8\u6A21\u5F0F", "\u8C03\u8BD5\u542F\u52A8\u6A21\u5F0F", "Debug Start Mode"],
    ["\u5207\u6362\u5E95\u90E8\u9762\u677F (Ctrl+J)", "\u5207\u6362\u5E95\u90E8\u9762\u677F (Ctrl+J)", "Toggle Bottom Panel (Ctrl+J)"],
    ["\u5207\u6362\u660E\u6697\u4E3B\u9898", "\u5207\u6362\u660E\u6697\u4E3B\u9898", "Toggle Theme"],
    ["\u5207\u6362\u4E2D\u82F1\u6587", "\u5207\u6362\u8BED\u8A00 (\u4E2D/EN)", "Switch Language (EN/\u4E2D)"],
    ["\u6784\u5EFA", "\u6784\u5EFA", "Build"],
    ["\u6784\u5EFA (F7)", "\u6784\u5EFA (F7)", "Build (F7)"],
    ["\u91CD\u5EFA", "\u91CD\u5EFA", "Rebuild"],
    ["\u91CD\u5EFA\u5168\u90E8", "\u91CD\u5EFA\u5168\u90E8", "Rebuild All"],
    ["\u6E05\u7406", "\u6E05\u7406", "Clean"],
    ["\u6E05\u7406\u4EA7\u7269", "\u6E05\u7406\u4EA7\u7269", "Clean"],
    ["\u23F9 \u7EC8\u6B62", "\u23F9 \u7EC8\u6B62", "\u23F9 Stop"],
    ["\u7EC8\u6B62\u5F53\u524D\u6784\u5EFA", "\u7EC8\u6B62\u5F53\u524D\u6784\u5EFA", "Stop Build"],
    ["\u4E0B\u8F7D", "\u4E0B\u8F7D", "Download"],
    ["\u4E0B\u8F7D (F8)", "\u4E0B\u8F7D (F8)", "Download (F8)"],
    ["\u8BA1\u5212", "\u8BA1\u5212", "Plan"],
    ["\u53EA\u8BFB\u4E0B\u8F7D\u8BA1\u5212", "\u53EA\u8BFB\u4E0B\u8F7D\u8BA1\u5212", "Flash Plan (Read-Only)"],
    ["\u76EE\u6807\u9009\u9879", "\u76EE\u6807\u9009\u9879", "Options"],
    ["\u76EE\u6807\u9009\u9879 (Alt+F7)", "\u76EE\u6807\u9009\u9879 (Alt+F7)", "Options for Target (Alt+F7)"],
    ["\u7EE7\u7EED", "\u7EE7\u7EED", "Continue"],
    ["\u7EE7\u7EED / \u8FD0\u884C (F5)", "\u7EE7\u7EED / \u8FD0\u884C (F5)", "Continue (F5)"],
    ["\u6682\u505C", "\u6682\u505C", "Pause"],
    ["\u6682\u505C\u6267\u884C\u5E76\u505C\u6838\uFF0C\u4FDD\u6301\u8C03\u8BD5\u8FDE\u63A5 (F6)", "\u6682\u505C\u6267\u884C\u5E76\u505C\u6838\uFF0C\u4FDD\u6301\u8C03\u8BD5\u8FDE\u63A5 (F6)", "Pause Core (F6)"],
    ["\u8DF3\u8FC7", "\u8DF3\u8FC7", "Step Over"],
    ["\u5355\u6B65\u8DF3\u8FC7 (F10)", "\u5355\u6B65\u8DF3\u8FC7 (F10)", "Step Over (F10)"],
    ["\u8DF3\u5165", "\u8DF3\u5165", "Step Into"],
    ["\u5355\u6B65\u8DF3\u5165 (F11)", "\u5355\u6B65\u8DF3\u5165 (F11)", "Step Into (F11)"],
    ["\u8DF3\u51FA", "\u8DF3\u51FA", "Step Out"],
    ["\u5355\u6B65\u8DF3\u51FA / Step Out (Shift+F11)", "\u5355\u6B65\u8DF3\u51FA (Shift+F11)", "Step Out (Shift+F11)"],
    ["\u5355\u6B65\u8DF3\u51FA (Shift+F11)", "\u5355\u6B65\u8DF3\u51FA (Shift+F11)", "Step Out (Shift+F11)"],
    ["\u5230\u5149\u6807", "\u5230\u5149\u6807", "Run to Cursor"],
    ["\u8FD0\u884C\u5230\u5149\u6807\u884C / Run to Cursor Line (Ctrl+F10)", "\u8FD0\u884C\u5230\u5149\u6807\u884C (Ctrl+F10)", "Run to Cursor Line (Ctrl+F10)"],
    ["\u8FD0\u884C\u5230\u5149\u6807\u884C (Ctrl+F10)", "\u8FD0\u884C\u5230\u5149\u6807\u884C (Ctrl+F10)", "Run to Cursor Line (Ctrl+F10)"],
    ["\u6307\u4EE4", "\u6307\u4EE4", "Step Inst"],
    ["\u6C47\u7F16\u5355\u6B65 (\u5355\u6761\u6307\u4EE4)", "\u6C47\u7F16\u5355\u6B65\uFF08\u5355\u6761\u6307\u4EE4\uFF09", "Step Instruction"],
    ["\u590D\u4F4D", "\u590D\u4F4D", "Reset"],
    ["\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5)", "\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5)", "Reset & Halt (Ctrl+Shift+F5)"],
    ["\u505C\u6B62", "\u505C\u6B62", "Stop"],
    ["\u505C\u6B62\u8C03\u8BD5\u5E76\u65AD\u5F00\u4F1A\u8BDD (Ctrl+F5)", "\u505C\u6B62\u8C03\u8BD5\u5E76\u65AD\u5F00\u4F1A\u8BDD (Ctrl+F5)", "Stop Debug (Ctrl+F5)"],
    ["\u8C03\u7528\u6808", "\u8C03\u7528\u6808", "Call Stack"],
    ["\u8C03\u7528\u6808\u4E0E\u5C40\u90E8\u53D8\u91CF", "\u8C03\u7528\u6808\u4E0E\u5C40\u90E8\u53D8\u91CF", "Call Stack & Locals"],
    ["\u5185\u5B58", "\u5185\u5B58", "Memory"],
    // Activity Bar & Sidebars
    ["\u5DE5\u7A0B\u8D44\u6E90\u7BA1\u7406\u5668", "\u5DE5\u7A0B\u8D44\u6E90\u7BA1\u7406\u5668", "Project Explorer"],
    ["\u5DE5\u7A0B\u641C\u7D22", "\u5DE5\u7A0B\u641C\u7D22", "Search in Project"],
    ["\u5DE5\u7A0B\u641C\u7D22 (Ctrl+Alt+F)", "\u5DE5\u7A0B\u641C\u7D22 (Ctrl+Alt+F)", "Find in Files (Ctrl+Alt+F)"],
    ["Git \u53D8\u66F4", "Git \u53D8\u66F4", "Source Control"],
    ["DWARF \u7B26\u53F7\u6D4F\u89C8\u5668", "DWARF \u7B26\u53F7\u6D4F\u89C8\u5668", "DWARF Symbols"],
    ["\u5916\u8BBE\u5BC4\u5B58\u5668", "\u5916\u8BBE\u5BC4\u5B58\u5668", "Peripherals"],
    ["+\u7EC4", "+\u7EC4", "+Group"],
    ["+\u6587\u4EF6", "+\u6587\u4EF6", "+File"],
    ["\u65B0\u5EFA Group", "\u65B0\u5EFA\u7EC4", "New Group"],
    ["\u65B0\u5EFA/\u6DFB\u52A0\u6587\u4EF6", "\u65B0\u5EFA/\u6DFB\u52A0\u6587\u4EF6", "New / Add File"],
    ["Keil \u2192 CMake \u5BFC\u51FA\u5411\u5BFC", "Keil \u2192 CMake \u5BFC\u51FA\u5411\u5BFC", "Keil \u2192 CMake Wizard"],
    ["\u70B9\u51FB\u5DE6\u4E0A\u89D2\u6587\u4EF6\u5939\u6253\u5F00 Keil \u6216 CMake \u5DE5\u7A0B\u3002", "\u70B9\u51FB\u5DE6\u4E0A\u89D2\u6587\u4EF6\u5939\u6253\u5F00 Keil \u6216 CMake \u5DE5\u7A0B\u3002", "Click Open Project to load a Keil or CMake project."],
    ["\u7B26\u53F7\u6D4F\u89C8\u5668 (ELF/AXF)", "\u7B26\u53F7\u6D4F\u89C8\u5668 (ELF/AXF)", "Symbols (ELF/AXF)"],
    ["\u641C\u7D22\u53D8\u91CF\u2026", "\u641C\u7D22\u53D8\u91CF\u2026", "Filter symbols\u2026"],
    ["\u641C\u7D22\u7B26\u53F7", "\u641C\u7D22\u7B26\u53F7", "Search symbols"],
    ["\u4EC5 RAM", "\u4EC5 RAM", "RAM only"],
    ["\u4EC5 32 \u4F4D", "\u4EC5 32 \u4F4D", "32-bit only"],
    ["\u5C1A\u672A\u52A0\u8F7D ELF/AXF", "\u5C1A\u672A\u52A0\u8F7D ELF/AXF", "No ELF/AXF loaded"],
    ["\u53D8\u91CF", "\u53D8\u91CF", "Symbol"],
    ["\u5730\u5740", "\u5730\u5740", "Address"],
    ["\u6DFB\u52A0", "\u6DFB\u52A0", "Add"],
    ["\u5916\u8BBE\u5BC4\u5B58\u5668 (SVD)", "\u5916\u8BBE\u5BC4\u5B58\u5668 (SVD)", "Peripherals (SVD)"],
    ["\u5237\u65B0", "\u5237\u65B0", "Refresh"],
    ["\u6253\u5F00\u5DE5\u7A0B\u540E\u81EA\u52A8\u89E3\u6790 CMSIS-SVD\u3002", "\u6253\u5F00\u5DE5\u7A0B\u540E\u81EA\u52A8\u89E3\u6790 CMSIS-SVD\u3002", "Open a project to load CMSIS-SVD."],
    ["\u9009\u62E9\u5916\u8BBE", "\u9009\u62E9\u5916\u8BBE", "Select peripheral"],
    ["\u8FC7\u6EE4\u5BC4\u5B58\u5668\u2026", "\u8FC7\u6EE4\u5BC4\u5B58\u5668\u2026", "Filter registers\u2026"],
    ["\u8FC7\u6EE4\u5BC4\u5B58\u5668", "\u8FC7\u6EE4\u5BC4\u5B58\u5668", "Filter registers"],
    ["\u6E90\u4EE3\u7801\u7BA1\u7406", "\u6E90\u4EE3\u7801\u7BA1\u7406", "Source Control"],
    ["\u66F4\u6539", "\u66F4\u6539", "Changes"],
    ["\u6253\u5F00\u5DE5\u7A0B\u540E\u81EA\u52A8\u8BFB\u53D6 Git \u4ED3\u5E93\u4E0E\u5B50\u6A21\u5757\u3002", "\u6253\u5F00\u5DE5\u7A0B\u540E\u81EA\u52A8\u8BFB\u53D6 Git \u4ED3\u5E93\u4E0E\u5B50\u6A21\u5757\u3002", "Open a project to inspect Git repositories."],
    ["\u5237\u65B0 Git \u72B6\u6001\u4E0E\u65F6\u95F4\u7EBF", "\u5237\u65B0 Git \u72B6\u6001\u4E0E\u65F6\u95F4\u7EBF", "Refresh Git status"],
    ["\u63D0\u4EA4\u4FE1\u606F\u2026", "\u63D0\u4EA4\u4FE1\u606F\u2026", "Commit message\u2026"],
    ["\u63D0\u4EA4", "\u63D0\u4EA4", "Commit"],
    ["\u5206\u652F", "\u5206\u652F", "Branch"],
    // Right Debug Sidebar
    ["\u6838\u5FC3\u5BC4\u5B58\u5668 (Registers)", "\u6838\u5FC3\u5BC4\u5B58\u5668", "Core Registers"],
    ["CPU \u5BC4\u5B58\u5668\u4E0E\u5C40\u90E8\u53D8\u91CF", "CPU \u5BC4\u5B58\u5668\u4E0E\u5C40\u90E8\u53D8\u91CF", "CPU Registers & Locals"],
    ["\u5730\u5740\u6216 file:line", "\u5730\u5740\u6216 file:line", "Address or file:line"],
    ["\u540C\u6B65", "\u540C\u6B65", "Sync"],
    ["\u8C03\u53C2", "\u8C03\u53C2", "Hot Tune"],
    ["\u8FD0\u884C\u6A21\u5F0F", "\u8FD0\u884C\u6A21\u5F0F", "Mode"],
    ["\u65E7\u2192\u65B0", "\u65E7\u2192\u65B0", "Old\u2192New"],
    ["\u72B6\u6001", "\u72B6\u6001", "Status"],
    ["<\u8F93\u5165\u53D8\u91CF\u540D\u56DE\u8F66\u52A0\u5165 Watch 1>", "<\u8F93\u5165\u53D8\u91CF\u540D\u56DE\u8F66\u52A0\u5165 Watch 1>", "<Enter variable name for Watch 1>"],
    ["<\u8F93\u5165\u53D8\u91CF\u540D\u56DE\u8F66\u52A0\u5165 Watch 2>", "<\u8F93\u5165\u53D8\u91CF\u540D\u56DE\u8F66\u52A0\u5165 Watch 2>", "<Enter variable name for Watch 2>"],
    ["\u6682\u505C/\u7EE7\u7EED\u8F6E\u8BE2", "\u6682\u505C/\u7EE7\u7EED\u8F6E\u8BE2", "Pause / Resume Polling"],
    ["\u5207\u6362\u5341\u8FDB\u5236/\u5341\u516D\u8FDB\u5236", "\u5207\u6362\u5341\u8FDB\u5236/\u5341\u516D\u8FDB\u5236", "Toggle Dec / Hex"],
    ["\u5BFC\u51FA CSV", "\u5BFC\u51FA CSV", "Export CSV"],
    ["\u5173\u95ED", "\u5173\u95ED", "Close"],
    ["\u53D6\u6D88", "\u53D6\u6D88", "Cancel"],
    ["\u786E\u8BA4", "\u786E\u8BA4", "Confirm"],
    ["\u786E\u5B9A", "\u786E\u5B9A", "OK"],
    ["\u5E94\u7528", "\u5E94\u7528", "Apply"],
    ["\u521B\u5EFA", "\u521B\u5EFA", "Create"],
    // Bottom Panel Tabs & Controls
    ["\u95EE\u9898", "\u95EE\u9898", "Problems"],
    ["\u8F93\u51FA", "\u8F93\u51FA", "Output"],
    ["\u7EC8\u7AEF", "\u7EC8\u7AEF", "Terminal"],
    ["\u8C03\u8BD5\u63A7\u5236\u53F0", "\u8C03\u8BD5\u63A7\u5236\u53F0", "Debug Console"],
    ["\u641C\u7D22\u7ED3\u679C", "\u641C\u7D22\u7ED3\u679C", "Search Results"],
    ["\u53CD\u6C47\u7F16", "\u53CD\u6C47\u7F16", "Disassembly"],
    ["MCP \u6388\u6743", "MCP \u6388\u6743", "MCP Grants"],
    ["\u9762\u677F", "\u9762\u677F", "Panel"],
    ["\u6E05\u7A7A\u8F93\u51FA", "\u6E05\u7A7A\u8F93\u51FA", "Clear Output"],
    ["\u6700\u5927\u5316\u6216\u8FD8\u539F\u9762\u677F", "\u6700\u5927\u5316\u6216\u8FD8\u539F\u9762\u677F", "Maximize / Restore Panel"],
    ["\u5173\u95ED\u9762\u677F (Ctrl+J)", "\u5173\u95ED\u9762\u677F (Ctrl+J)", "Close Panel (Ctrl+J)"],
    ["\u5173\u95ED\u5E95\u90E8\u9762\u677F", "\u5173\u95ED\u5E95\u90E8\u9762\u677F", "Close Bottom Panel"],
    ["\u672A\u542F\u52A8\u7EC8\u7AEF", "\u672A\u542F\u52A8\u7EC8\u7AEF", "No terminal"],
    ["+ \u65B0\u5EFA", "+ \u65B0\u5EFA", "+ New"],
    ["\u25EB \u62C6\u5206", "\u25EB \u62C6\u5206", "\u25EB Split"],
    ["\u232B \u6E05\u5C4F", "\u232B \u6E05\u5C4F", "\u232B Clear"],
    ["\u{1F5D1} \u7EC8\u6B62", "\u{1F5D1} \u7EC8\u6B62", "\u{1F5D1} Kill"],
    ["\u65B0\u5EFA\u7EC8\u7AEF", "\u65B0\u5EFA\u7EC8\u7AEF", "New Terminal"],
    ["\u62C6\u5206\u5F53\u524D\u7EC8\u7AEF (Ctrl+Shift+5)", "\u62C6\u5206\u5F53\u524D\u7EC8\u7AEF (Ctrl+Shift+5)", "Split Terminal (Ctrl+Shift+5)"],
    ["\u6E05\u7A7A\u5F53\u524D\u7EC8\u7AEF\u8F93\u51FA", "\u6E05\u7A7A\u5F53\u524D\u7EC8\u7AEF\u8F93\u51FA", "Clear Terminal"],
    ["\u7EC8\u6B62\u5F53\u524D\u7EC8\u7AEF (Del)", "\u7EC8\u6B62\u5F53\u524D\u7EC8\u7AEF (Del)", "Kill Terminal (Del)"],
    ["\u6309 Ctrl+Alt+F \u6253\u5F00\u67E5\u627E\u7A97\u53E3\uFF0C\u70B9\u51FB Find All \u5728\u6B64\u663E\u793A Keil \u98CE\u683C\u641C\u7D22\u7ED3\u679C\uFF08\u70B9\u51FB\u4EFB\u610F\u884C\u8DF3\u8F6C\uFF09\u3002", "\u6309 Ctrl+Alt+F \u6253\u5F00\u67E5\u627E\u7A97\u53E3\uFF0C\u70B9\u51FB\u300C\u67E5\u627E\u5168\u90E8\u300D\u5728\u6B64\u663E\u793A\u641C\u7D22\u7ED3\u679C\uFF08\u70B9\u51FB\u4EFB\u610F\u884C\u8DF3\u8F6C\uFF09\u3002", "Press Ctrl+Alt+F to open Find in Files. Click Find All to list matches here."],
    ["0x08000200 (\u7559\u7A7A\u8DDF\u968F PC)", "0x08000200\uFF08\u7559\u7A7A\u8DDF\u968F PC\uFF09", "0x08000200 (blank = follow PC)"],
    ["\u8DDF\u968F PC", "\u8DDF\u968F PC", "Follow PC"],
    ["\u5355\u6761\u6C47\u7F16\u6307\u4EE4\u6B65\u8FDB", "\u5355\u6761\u6C47\u7F16\u6307\u4EE4\u6B65\u8FDB", "Step one instruction"],
    ["\u673A\u5668\u7801", "\u673A\u5668\u7801", "Bytes"],
    ["\u6E90\u7801/\u7B26\u53F7", "\u6E90\u7801/\u7B26\u53F7", "Source / Symbol"],
    ["\u8BFB\u53D6", "\u8BFB\u53D6", "Read"],
    ["\u7EA7\u522B", "\u7EA7\u522B", "Severity"],
    ["\u4F4D\u7F6E", "\u4F4D\u7F6E", "Location"],
    ["\u4FE1\u606F", "\u4FE1\u606F", "Message"],
    ["Agent \u8C03\u53C2\u7533\u8BF7\u9700\u672C\u673A\u4E00\u6B21\u6027\u6279\u51C6\u3002", "\u4EE3\u7406\u8C03\u53C2\u7533\u8BF7\u9700\u672C\u673A\u4E00\u6B21\u6027\u6279\u51C6\u3002", "Agent tune requests require local one-time approval."],
    ["\u6765\u6E90", "\u6765\u6E90", "Source"],
    ["\u8BE6\u60C5", "\u8BE6\u60C5", "Detail"],
    ["\u64CD\u4F5C", "\u64CD\u4F5C", "Action"],
    ["\u25B6 \u542F\u52A8 Trace", "\u25B6 \u542F\u52A8\u8DDF\u8E2A", "\u25B6 Start Trace"],
    ["\u6E05\u7A7A", "\u6E05\u7A7A", "Clear"],
    ["\u7C7B\u578B", "\u7C7B\u578B", "Type"],
    ["\u5185\u5BB9", "\u5185\u5BB9", "Data"],
    ["\u6253\u5F00\u5DE6\u4FA7\u5DE5\u7A0B\u6587\u4EF6\u5F00\u59CB\u7F16\u8F91\u4E0E\u6D4F\u89C8", "\u6253\u5F00\u5DE6\u4FA7\u5DE5\u7A0B\u6587\u4EF6\u5F00\u59CB\u7F16\u8F91\u4E0E\u6D4F\u89C8", "Open a file from Project Explorer to start editing"],
    ["\u4ECE\u5DE6\u4FA7\u5DE5\u7A0B\u6811\u70B9\u51FB\u6E90\u6587\u4EF6\u6253\u5F00\uFF0C\u6216\u6309 Ctrl+O \u6253\u5F00\u6587\u4EF6\u2026", "\u4ECE\u5DE6\u4FA7\u5DE5\u7A0B\u6811\u70B9\u51FB\u6E90\u6587\u4EF6\u6253\u5F00\uFF0C\u6216\u6309 Ctrl+O \u6253\u5F00\u6587\u4EF6\u2026", "Select a source file on the left, or press Ctrl+O to open a file\u2026"],
    ["\u8DF3\u8F6C\u5230\u884C (Ctrl+G)", "\u8DF3\u8F6C\u5230\u884C (Ctrl+G)", "Go to Line (Ctrl+G)"],
    ["C/C++ \u8BED\u8A00\u5F15\u64CE\u72B6\u6001\uFF08\u70B9\u51FB\u67E5\u770B/\u91CD\u8FDE\uFF09", "C/C++ \u8BED\u8A00\u5F15\u64CE\u72B6\u6001\uFF08\u70B9\u51FB\u67E5\u770B/\u91CD\u8FDE\uFF09", "C/C++ Language Server Status (Click to inspect/reconnect)"],
    ["\u5207\u6362\u95EE\u9898\u9762\u677F", "\u5207\u6362\u95EE\u9898\u9762\u677F", "Toggle Problems Panel"],
    // Common Dialogs
    ["\u8FDB\u5165\u8FD0\u884C\u6001\u8C03\u8BD5 (Live Debug)", "\u8FDB\u5165\u8FD0\u884C\u6001\u8C03\u8BD5", "Start Live Debug"],
    ["\u63A2\u9488", "\u63A2\u9488", "Probe"],
    ["\u82AF\u7247\u578B\u53F7", "\u82AF\u7247\u578B\u53F7", "Device / Chip"],
    ["ELF / AXF \u56FA\u4EF6\u8DEF\u5F84", "ELF / AXF \u56FA\u4EF6\u8DEF\u5F84", "ELF / AXF Firmware Path"],
    ["\u5B89\u5168\u767D\u540D\u5355 TOML\uFF08\u53EF\u9009\uFF0C\u4E0D\u586B\u4E3A\u7EAF\u53EA\u8BFB\uFF09", "\u5B89\u5168\u767D\u540D\u5355 TOML\uFF08\u53EF\u9009\uFF0C\u7559\u7A7A\u4E3A\u53EA\u8BFB\uFF09", "Safety Whitelist TOML (optional, blank = read-only)"],
    ["\u7559\u7A7A\u5219\u4E3A\u53EA\u8BFB\u6A21\u5F0F", "\u7559\u7A7A\u5219\u4E3A\u53EA\u8BFB\u6A21\u5F0F", "Leave blank for read-only mode"],
    ["\u4E0D\u505C\u6838\u8FDE\u63A5\u5E76\u6253\u5F00 Live Watch", "\u4E0D\u505C\u6838\u8FDE\u63A5\u5E76\u6253\u5F00 Live Watch", "Attach Live (No-Halt) & Open Watch"],
    ["\u786E\u8BA4\u8FD0\u884C\u6001\u70ED\u4FEE\u6539", "\u786E\u8BA4\u8FD0\u884C\u6001\u70ED\u4FEE\u6539", "Confirm Live Hot-Tune"],
    ["\u786E\u8BA4\u5199\u5165\u5E76\u56DE\u8BFB\u9A8C\u8BC1", "\u786E\u8BA4\u5199\u5165\u5E76\u56DE\u8BFB\u9A8C\u8BC1", "Write & Verify Readback"],
    ["\u786E\u8BA4\u6267\u884C Keil \u6784\u5EFA", "\u786E\u8BA4\u6267\u884C Keil \u6784\u5EFA", "Confirm Keil Build"],
    ["\u672C\u6B21\u4F1A\u8BDD\u8BB0\u4F4F\u6B64\u5DE5\u7A0B\u4FE1\u4EFB\uFF0C\u540E\u7EED\u6309 F7 \u76F4\u63A5\u5F00\u59CB\u6784\u5EFA", "\u672C\u6B21\u4F1A\u8BDD\u8BB0\u4F4F\u6B64\u5DE5\u7A0B\u4FE1\u4EFB\uFF0C\u540E\u7EED\u6309 F7 \u76F4\u63A5\u5F00\u59CB\u6784\u5EFA", "Trust this project for this session (F7 builds immediately)"],
    ["\u4FE1\u4EFB\u5E76\u8FD0\u884C UV4", "\u4FE1\u4EFB\u5E76\u8FD0\u884C UV4", "Trust & Run UV4"],
    ["Find in Files\uFF08\u53EF\u62D6\u52A8\uFF09", "\u5728\u6587\u4EF6\u4E2D\u67E5\u627E\uFF08\u53EF\u62D6\u52A8\uFF09", "Find in Files (Draggable)"],
    ["\u5173\u95ED\u67E5\u627E\u7A97\u53E3", "\u5173\u95ED\u67E5\u627E\u7A97\u53E3", "Close Find Dialog"],
    ["Find what:", "\u67E5\u627E\u5185\u5BB9:", "Find what:"],
    ["File types:", "\u6587\u4EF6\u7C7B\u578B:", "File types:"],
    ["Look in:", "\u67E5\u627E\u8303\u56F4:", "Look in:"],
    ["Current Project (\u5168\u90E8\u5DE5\u7A0B\u6587\u4EF6)", "\u5F53\u524D\u5DE5\u7A0B\uFF08\u5168\u90E8\u6587\u4EF6\uFF09", "Current Project (All files)"],
    ["Project Folder (\u6574\u4E2A\u76EE\u5F55)", "\u5DE5\u7A0B\u76EE\u5F55\uFF08\u6574\u4E2A\u6587\u4EF6\u5939\uFF09", "Project Folder (Entire directory)"],
    ["All Open Documents (\u5DF2\u6253\u5F00\u6807\u7B7E)", "\u5DF2\u6253\u5F00\u6587\u4EF6", "All Open Documents"],
    ["Current Document (\u5F53\u524D\u6587\u4EF6)", "\u5F53\u524D\u6587\u4EF6", "Current Document"],
    ["Find All", "\u67E5\u627E\u5168\u90E8", "Find All"],
    ["\u6587\u4EF6\u56FE\u6807\u4E3B\u9898", "\u6587\u4EF6\u56FE\u6807\u4E3B\u9898", "File Icon Theme"],
    ["\u5BFC\u5165\u4E3B\u9898", "\u5BFC\u5165\u4E3B\u9898", "Import Theme"],
    ["\u65B0\u5EFA/\u6DFB\u52A0\u6587\u4EF6\u5230\u5DE5\u7A0B", "\u65B0\u5EFA/\u6DFB\u52A0\u6587\u4EF6\u5230\u5DE5\u7A0B", "New / Add File to Project"],
    ["\u82E5\u78C1\u76D8\u4E0D\u5B58\u5728\u5219\u81EA\u52A8\u521B\u5EFA", "\u82E5\u78C1\u76D8\u4E0D\u5B58\u5728\u5219\u81EA\u52A8\u521B\u5EFA", "Create file on disk if missing"],
    ["\u6D4F\u89C8\u5DF2\u6709\u6587\u4EF6\u2026", "\u6D4F\u89C8\u5DF2\u6709\u6587\u4EF6\u2026", "Browse Existing File\u2026"],
    ["\u8F93\u5165\u53D8\u91CF\u540D\u2026", "\u8F93\u5165\u53D8\u91CF\u540D\u2026", "Variable name\u2026"],
    ["\u4FDD\u5B58 (Ctrl+S)", "\u4FDD\u5B58 (Ctrl+S)", "Save (Ctrl+S)"]
  ];
  var REVERSE_MAP = /* @__PURE__ */ new Map();
  for (const [src, zh, en] of PAIRS) {
    const entry = { zh, en };
    REVERSE_MAP.set(src, entry);
    REVERSE_MAP.set(zh, entry);
    REVERSE_MAP.set(en, entry);
  }
  var origText = /* @__PURE__ */ new WeakMap();
  var origAttr = /* @__PURE__ */ new WeakMap();
  var SKIP_SELECTOR = "#rawBuildLog, #eventLog, #findResultsBox, #traceItmConsole, .monaco-editor, .xterm, #scope-plot, #scope-value-list, #scopeSymTree, #scopeChannelList, #scopeConnStatus, #scopeRecordInfo, #projectTree, #gitTimelineList, #svdRegList, code, pre, script, style, textarea";
  var currentLocale = "zh";
  var observer = null;
  var pendingFlush = false;
  var localeCallbacks = [];
  function getLocale() {
    return currentLocale;
  }
  function t(zh, en) {
    return currentLocale === "en" ? en : zh;
  }
  function lookupTranslation(raw, locale) {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const hit = REVERSE_MAP.get(trimmed);
    if (!hit) return null;
    const next = locale === "en" ? hit.en : hit.zh;
    if (next === trimmed) return null;
    const lead = raw.slice(0, raw.indexOf(trimmed));
    const tail = raw.slice(raw.indexOf(trimmed) + trimmed.length);
    return `${lead}${next}${tail}`;
  }
  function shouldSkipElement(el2) {
    if (!el2) return true;
    if (el2.closest(SKIP_SELECTOR)) return true;
    return false;
  }
  function translateTextNode(node, locale, skipCheck = true) {
    if (skipCheck && shouldSkipElement(node.parentElement)) return;
    const cur = node.nodeValue ?? "";
    if (!origText.has(node)) {
      origText.set(node, cur);
    }
    const base = origText.get(node) ?? cur;
    const target = lookupTranslation(base, locale) ?? lookupTranslation(cur, locale);
    if (target !== null && target !== cur) {
      node.nodeValue = target;
    } else if (locale === "zh" && target === null) {
      const fromBase = lookupTranslation(base, "zh");
      if (fromBase !== null && fromBase !== cur) node.nodeValue = fromBase;
    }
  }
  var ATTRS = ["title", "aria-label", "placeholder"];
  function translateElementAttrs(el2, locale, skipCheck = true) {
    if (skipCheck && shouldSkipElement(el2)) return;
    let map = origAttr.get(el2);
    if (!map) {
      map = /* @__PURE__ */ new Map();
      origAttr.set(el2, map);
    }
    for (const attr of ATTRS) {
      const val = el2.getAttribute(attr);
      if (val === null) continue;
      if (!map.has(attr)) map.set(attr, val);
      const base = map.get(attr) ?? val;
      const target = lookupTranslation(base, locale) ?? lookupTranslation(val, locale);
      if (target !== null && target !== val) {
        el2.setAttribute(attr, target);
      }
    }
  }
  function translateDom(root = document.body, locale = currentLocale) {
    if (!root) return;
    if (root instanceof Element) {
      if (shouldSkipElement(root)) return;
      translateElementAttrs(root, locale, false);
    }
    const walker = document.createTreeWalker(
      root,
      NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT,
      {
        acceptNode(node2) {
          if (node2.nodeType === Node.ELEMENT_NODE && node2.matches(SKIP_SELECTOR)) {
            return NodeFilter.FILTER_REJECT;
          }
          return NodeFilter.FILTER_ACCEPT;
        }
      }
    );
    let node;
    while (node = walker.nextNode()) {
      if (node.nodeType === Node.TEXT_NODE) {
        translateTextNode(node, locale, false);
      } else if (node.nodeType === Node.ELEMENT_NODE) {
        translateElementAttrs(node, locale, false);
      }
    }
  }
  function updateToggleUi(locale) {
    document.documentElement.lang = locale === "en" ? "en" : "zh-CN";
    document.documentElement.dataset.locale = locale;
    const btn = document.getElementById("langToggleBtn");
    if (btn) {
      btn.textContent = locale === "en" ? "\u4E2D" : "EN";
      btn.title = locale === "en" ? "Switch to Chinese (\u4E2D\u6587)" : "\u5207\u6362\u4E3A\u82F1\u6587 (English)";
      btn.setAttribute("aria-label", btn.title);
    }
    const menuBtn = document.getElementById("menuLocaleBtn");
    if (menuBtn) {
      menuBtn.textContent = locale === "en" ? "Language: \u4E2D\u6587 (Switch to Chinese)" : "\u5207\u6362\u8BED\u8A00\uFF1AEnglish";
    }
  }
  function setLocale(locale) {
    currentLocale = locale === "en" ? "en" : "zh";
    try {
      localStorage.setItem(STORAGE_KEY, currentLocale);
    } catch {
    }
    updateToggleUi(currentLocale);
    translateDom(document.body, currentLocale);
    for (const cb of localeCallbacks) {
      try {
        cb(currentLocale);
      } catch {
      }
    }
  }
  function toggleLocale() {
    setLocale(currentLocale === "zh" ? "en" : "zh");
  }
  function startObserver() {
    if (observer || typeof MutationObserver === "undefined") return;
    const pendingNodes = /* @__PURE__ */ new Set();
    observer = new MutationObserver((records) => {
      for (const rec of records) {
        if (rec.type === "characterData") {
          const parent = rec.target.parentElement;
          if (parent && !shouldSkipElement(parent)) pendingNodes.add(rec.target);
        } else if (rec.type === "childList") {
          if (rec.target instanceof Element && shouldSkipElement(rec.target)) continue;
          for (const added of rec.addedNodes) {
            if (added.nodeType === Node.ELEMENT_NODE) {
              if (!added.matches(SKIP_SELECTOR)) pendingNodes.add(added);
            } else if (added.nodeType === Node.TEXT_NODE) {
              pendingNodes.add(added);
            }
          }
        }
      }
      if (pendingNodes.size === 0 || pendingFlush) return;
      pendingFlush = true;
      queueMicrotask(() => {
        pendingFlush = false;
        const batch = Array.from(pendingNodes);
        pendingNodes.clear();
        for (const n of batch) {
          if (!n.isConnected) continue;
          if (n.nodeType === Node.TEXT_NODE) {
            translateTextNode(n, currentLocale);
          } else if (n.nodeType === Node.ELEMENT_NODE) {
            translateDom(n, currentLocale);
          }
        }
      });
    });
    observer.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true
    });
  }
  function initI18n() {
    let saved = null;
    try {
      saved = localStorage.getItem(STORAGE_KEY);
    } catch {
    }
    currentLocale = saved === "en" ? "en" : "zh";
    updateToggleUi(currentLocale);
    translateDom(document.body, currentLocale);
    startObserver();
  }

  // src/debug/breakpointsDialog.ts
  var selectedKey = null;
  var selectedId = null;
  var onSnapshotCb = null;
  var onChangedCb = null;
  function registerBreakpointsDialogCallbacks(onSnapshot, onChanged) {
    onSnapshotCb = onSnapshot;
    onChangedCb = onChanged;
  }
  function normalizeAccessFromChecks() {
    const rd = Boolean($("bpDlgAccessRead")?.checked);
    const wr = Boolean($("bpDlgAccessWrite")?.checked);
    if (rd && wr) return "read_write";
    if (rd) return "read";
    if (wr) return "write";
    return null;
  }
  function syncAccessControls() {
    const access = normalizeAccessFromChecks();
    const isWp = access !== null;
    const sizeInput = $("bpDlgSize");
    const unitBytes = $("bpDlgUnitBytes");
    const unitObjects = $("bpDlgUnitObjects");
    if (sizeInput) sizeInput.disabled = !isWp;
    if (unitBytes) unitBytes.disabled = !isWp;
    if (unitObjects) unitObjects.disabled = !isWp;
  }
  function setStatus(msg, isError = false) {
    const node = $("bpDlgStatus");
    if (!node) return;
    node.textContent = msg;
    node.style.color = isError ? "var(--err)" : "var(--muted)";
  }
  function formatAccessShort(access) {
    if (access === "read") return "R";
    if (access === "write") return "W";
    if (access === "read_write") return "RW";
    return "";
  }
  function parseSourceLineExpr(raw) {
    const m = /^(.+):(\d+)$/.exec(raw.trim());
    if (!m || raw.trim().toLowerCase().startsWith("0x")) return null;
    const ln = Number.parseInt(m[2], 10);
    if (!Number.isInteger(ln) || ln <= 0) return null;
    return { file: m[1].trim(), line: ln };
  }
  function fillFormFromItem(item) {
    const expr = item.expression || (item.file && item.line ? `${item.file}:${item.line}` : "") || (item.address ? `0x${item.address.toString(16).padStart(8, "0")}` : "");
    $("bpDlgExpr").value = expr;
    $("bpDlgCond").value = item.condition || "";
    $("bpDlgCount").value = String(Math.max(1, item.hit_count_target || 1));
    $("bpDlgCmd").value = item.command || "";
    $("bpDlgAccessRead").checked = item.access === "read" || item.access === "read_write";
    $("bpDlgAccessWrite").checked = item.access === "write" || item.access === "read_write";
    $("bpDlgSize").value = String(Math.max(1, item.size || 1));
    const unitObjects = $("bpDlgUnitObjects");
    const unitBytes = $("bpDlgUnitBytes");
    if (item.size_unit === "objects") {
      unitObjects.checked = true;
    } else {
      unitBytes.checked = true;
    }
    syncAccessControls();
  }
  function upsertLocalConfig(cfg) {
    const list = state.breakpointConfigs || [];
    const idx = list.findIndex((c) => c.key === cfg.key);
    if (idx >= 0) list[idx] = cfg;
    else list.push(cfg);
    state.breakpointConfigs = list;
    saveBreakpointConfigsToStorage();
    if (cfg.kind === "execution" && cfg.file && cfg.line) {
      const key = normalizePathKey(cfg.file);
      let set = state.sourceBreakpoints.get(key);
      if (!set) {
        set = /* @__PURE__ */ new Set();
        state.sourceBreakpoints.set(key, set);
      }
      set.add(cfg.line);
      saveBreakpointsToStorage();
    }
  }
  function removeLocalConfigForSource(filePath, line) {
    const norm = normalizePathKey(filePath);
    const base = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
    state.breakpointConfigs = (state.breakpointConfigs || []).filter((c) => {
      if (c.kind !== "execution" || !c.file || c.line !== line) return true;
      const cn = normalizePathKey(c.file);
      const cbase = (c.file.split(/[\\/]/).pop() || c.file).toLowerCase();
      return cn !== norm && cbase !== base;
    });
    saveBreakpointConfigsToStorage();
  }
  function getSavedConfigForSource(filePath, line) {
    const norm = normalizePathKey(filePath);
    const base = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
    return (state.breakpointConfigs || []).find((c) => {
      if (c.kind !== "execution" || !c.file || c.line !== line) return false;
      const cn = normalizePathKey(c.file);
      const cbase = (c.file.split(/[\\/]/).pop() || c.file).toLowerCase();
      return cn === norm || cbase === base;
    });
  }
  function renderBreakpointsDialogList() {
    const listEl = $("bpDlgList");
    if (!listEl) return;
    listEl.replaceChildren();
    const bound = state.activeSession ? state.boundBreakpoints || [] : [];
    const saved = state.breakpointConfigs || [];
    let fpbCount = 0;
    let dwtCount = 0;
    const rows = [];
    if (state.activeSession && bound.length > 0) {
      for (const b of bound) {
        const isWp = b.kind === "watchpoint";
        if (isWp && b.enabled !== false) dwtCount += 1;
        if (!isWp && b.enabled !== false) fpbCount += 1;
        const base = b.file ? b.file.split(/[\\/]/).pop() || b.file : "";
        const loc = isWp ? `${b.expression || `0x${b.address.toString(16).padStart(8, "0")}`} @ 0x${b.address.toString(16).padStart(8, "0")}` : base && b.line ? `${base}:${b.line} @ 0x${b.address.toString(16).padStart(8, "0")}` : `0x${b.address.toString(16).padStart(8, "0")}${b.symbol ? ` (${b.symbol})` : ""}`;
        const metaParts = [];
        if (b.condition) metaParts.push(`if ${b.condition}`);
        if ((b.hit_count_target || 1) > 1) metaParts.push(`cnt ${b.hit_count || 0}/${b.hit_count_target}`);
        if ((b.total_hits || 0) > 0) metaParts.push(`hits=${b.total_hits}`);
        if (b.command) metaParts.push(`log: ${b.command}`);
        const rKey = `bound:${b.id ?? b.address}`;
        rows.push({
          rowKey: rKey,
          id: b.id ?? null,
          kind: isWp ? "watchpoint" : "execution",
          enabled: b.enabled !== false,
          label: isWp ? `${loc} [${formatAccessShort(b.access)} ${b.size || 4}B${b.watchpoint_mode === "hw_value" || b.hw_match_value != null ? " \xB7 HW" : b.watchpoint_mode === "sw_poll" ? " \xB7 SW-Poll" : b.condition ? " \xB7 SW" : ""}]` : loc,
          meta: metaParts.join(" \xB7 "),
          err: b.last_error || null,
          onSelect: () => {
            selectedKey = rKey;
            selectedId = b.id ?? null;
            fillFormFromItem(b);
            renderBreakpointsDialogList();
          },
          onToggle: async (checked) => {
            if (b.id == null) return;
            const { json } = await api("/api/debug/breakpoint", {
              method: "POST",
              body: JSON.stringify({
                session_id: state.activeSession?.session_id,
                action: "toggle",
                id: b.id,
                enabled: checked
              })
            });
            if (json.ok) onSnapshotCb?.(json.data);
            else setStatus(json.error?.message || "Toggle failed", true);
          }
        });
      }
    } else {
      for (const c of saved) {
        const isWp = c.kind === "watchpoint";
        const metaParts = [];
        if (c.condition) metaParts.push(`if ${c.condition}`);
        if ((c.hit_count_target || 1) > 1) metaParts.push(`cnt 1/${c.hit_count_target}`);
        if (c.command) metaParts.push(`log: ${c.command}`);
        rows.push({
          rowKey: `saved:${c.key}`,
          id: null,
          kind: c.kind,
          enabled: c.enabled,
          label: isWp ? `${c.expression} [${formatAccessShort(c.access)} ${c.size || 1}${c.size_unit === "objects" ? " obj" : "B"}]` : c.expression,
          meta: metaParts.join(" \xB7 ") || "\u5F85\u8C03\u8BD5\u4F1A\u8BDD\u8FDE\u63A5\u540E\u540C\u6B65",
          err: null,
          onSelect: () => {
            selectedKey = `saved:${c.key}`;
            selectedId = null;
            fillFormFromItem(c);
            renderBreakpointsDialogList();
          },
          onToggle: async (checked) => {
            c.enabled = checked;
            saveBreakpointConfigsToStorage();
            onChangedCb?.();
            renderBreakpointsDialogList();
          }
        });
      }
      for (const [key, set] of state.sourceBreakpoints.entries()) {
        const openTab = state.openTabs.find((t2) => normalizePathKey(t2.path) === key);
        const fullPath = openTab?.path || key;
        const base = fullPath.split(/[\\/]/).pop() || fullPath;
        for (const ln of Array.from(set).sort((a, b) => a - b)) {
          if (getSavedConfigForSource(fullPath, ln)) continue;
          const rKey = `src:${key}:${ln}`;
          rows.push({
            rowKey: rKey,
            id: null,
            kind: "execution",
            enabled: true,
            label: `${base}:${ln}`,
            meta: "\u6E90\u7801\u65AD\u70B9 (\u5F85\u540C\u6B65)",
            err: null,
            onSelect: () => {
              selectedKey = rKey;
              selectedId = null;
              fillFormFromItem({ file: fullPath, line: ln, hit_count_target: 1 });
              renderBreakpointsDialogList();
            },
            onToggle: async () => {
            }
          });
        }
      }
    }
    if (!rows.length) {
      listEl.appendChild(el("div", {
        class: "muted small",
        style: "padding:12px;text-align:center",
        text: "\u6682\u65E0\u65AD\u70B9\u6216\u6570\u636E\u89C2\u5BDF\u70B9\u3002\u5728\u4E0B\u65B9\u8F93\u5165 Expression \u540E\u70B9\u51FB Define \u6DFB\u52A0\u3002"
      }));
    } else {
      for (const r of rows) {
        const badgeClass = r.kind === "watchpoint" ? "bp-dlg-kind is-wp" : r.meta.includes("if ") ? "bp-dlg-kind is-cond" : "bp-dlg-kind";
        const badgeText = r.kind === "watchpoint" ? "DWT" : r.meta.includes("if ") ? "IF" : "BP";
        const chk = el("input", {
          type: "checkbox",
          onclick: (e) => e.stopPropagation(),
          onchange: (e) => {
            void r.onToggle(e.target.checked);
          }
        });
        chk.checked = r.enabled;
        listEl.appendChild(el("div", {
          class: `bp-dlg-row${selectedKey === r.rowKey ? " is-selected" : ""}`,
          onclick: r.onSelect
        }, [
          chk,
          el("span", { class: badgeClass, text: badgeText }),
          el("div", { style: "min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" }, [
            el("span", { text: r.label }),
            r.meta ? el("span", { class: "muted", text: `  \u2014  ${r.meta}` }) : el("span")
          ]),
          r.err ? el("span", { class: "bp-badge-failed", text: `\u26A0 ${r.err}` }) : el("span")
        ]));
      }
    }
    const killSel = $("bpDlgKillSelBtn");
    if (killSel) killSel.disabled = !selectedKey;
    if (state.activeSession) {
      setStatus(`FPB: ${fpbCount}/6 \xB7 DWT: ${dwtCount}/4`);
    } else {
      setStatus("\u672A\u8FDE\u63A5\u8C03\u8BD5\u5668\uFF1A\u65AD\u70B9\u4E0E\u89C2\u5BDF\u70B9\u5DF2\u4FDD\u5B58\u5230\u672C\u5730\uFF0C\u5F00\u59CB\u8C03\u8BD5\u65F6\u81EA\u52A8\u540C\u6B65\u3002");
    }
  }
  function openBreakpointsDialog(prefill) {
    const dlg = $("breakpointsDialog");
    if (!dlg) return;
    selectedId = prefill?.editId ?? null;
    selectedKey = prefill?.editKey ?? (prefill?.editId != null ? `bound:${prefill.editId}` : null);
    if (prefill) {
      fillFormFromItem({
        expression: prefill.expression,
        condition: prefill.condition,
        hit_count_target: prefill.count,
        command: prefill.command,
        access: prefill.access ?? null,
        size: prefill.size ?? 1,
        size_unit: prefill.size_unit ?? "bytes"
      });
    } else {
      syncAccessControls();
    }
    renderBreakpointsDialogList();
    if (!dlg.open) dlg.showModal();
    $("bpDlgExpr")?.focus();
  }
  async function handleDefine() {
    const expr = $("bpDlgExpr").value.trim();
    if (!expr) {
      setStatus("\u8BF7\u8F93\u5165 Expression (\u5982 main.c:42\u30010x08000208 \u6216 huart3.RxState)\u3002", true);
      return;
    }
    const condRaw = $("bpDlgCond").value.trim();
    const countVal = Math.max(1, Number.parseInt($("bpDlgCount").value || "1", 10) || 1);
    const cmdRaw = $("bpDlgCmd").value.trim();
    const access = normalizeAccessFromChecks();
    const sizeVal = Math.max(1, Number.parseInt($("bpDlgSize").value || "1", 10) || 1);
    const sizeUnit = $("bpDlgUnitObjects").checked ? "objects" : "bytes";
    const fl = access === null ? parseSourceLineExpr(expr) : null;
    const isAddr = access === null && /^0x[0-9a-f]+$/i.test(expr);
    const payload = {
      action: selectedId != null ? "update" : "set",
      kind: access !== null ? "watchpoint" : "execution",
      expression: expr,
      condition: condRaw || void 0,
      hit_count_target: countVal,
      command: cmdRaw || void 0,
      enabled: true
    };
    if (selectedId != null) payload.id = selectedId;
    if (access !== null) {
      payload.access = access;
      payload.size = sizeVal;
      payload.size_unit = sizeUnit;
    } else if (fl) {
      payload.file = fl.file;
      payload.line = fl.line;
    } else if (isAddr) {
      payload.address = Number.parseInt(expr, 16);
    }
    const cfgKey = access !== null ? `wp:${expr}:${access}` : fl ? `src:${normalizePathKey(fl.file)}:${fl.line}` : `exec:${expr}`;
    const cfg = {
      key: cfgKey,
      kind: access !== null ? "watchpoint" : "execution",
      expression: expr,
      file: fl?.file ?? null,
      line: fl?.line ?? null,
      address: isAddr ? Number.parseInt(expr, 16) : null,
      condition: condRaw || null,
      hit_count_target: countVal,
      command: cmdRaw || null,
      access,
      size: access !== null ? sizeVal : null,
      size_unit: access !== null ? sizeUnit : void 0,
      enabled: true
    };
    if (state.activeSession) {
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({ ...payload, session_id: state.activeSession.session_id })
      });
      if (!json.ok) {
        setStatus(json.error?.message || "Define breakpoint failed", true);
        return;
      }
      upsertLocalConfig(cfg);
      onSnapshotCb?.(json.data);
      selectedId = null;
      logEvent(`Defined ${cfg.kind === "watchpoint" ? "DWT watchpoint" : "breakpoint"}: ${expr}`, "ok");
      renderBreakpointsDialogList();
    } else {
      upsertLocalConfig(cfg);
      onChangedCb?.();
      renderBreakpointsDialogList();
      setStatus("\u5DF2\u4FDD\u5B58\u914D\u7F6E\uFF0C\u8FDE\u63A5\u8C03\u8BD5\u5668\u540E\u81EA\u52A8\u4E0B\u53D1\u3002");
    }
  }
  async function handleKillSelected() {
    if (!selectedKey) return;
    if (state.activeSession && selectedId != null) {
      const target = (state.boundBreakpoints || []).find((b) => b.id === selectedId);
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession.session_id,
          action: "clear",
          id: selectedId
        })
      });
      if (!json.ok) {
        setStatus(json.error?.message || "Kill selected failed", true);
        return;
      }
      if (target?.file && target?.line) {
        const k = normalizePathKey(target.file);
        state.sourceBreakpoints.get(k)?.delete(target.line);
        if (state.sourceBreakpoints.get(k)?.size === 0) state.sourceBreakpoints.delete(k);
        saveBreakpointsToStorage();
        removeLocalConfigForSource(target.file, target.line);
      } else if (target?.kind === "watchpoint") {
        state.breakpointConfigs = (state.breakpointConfigs || []).filter(
          (c) => !(c.kind === "watchpoint" && c.expression === target.expression)
        );
        saveBreakpointConfigsToStorage();
      }
      selectedKey = null;
      selectedId = null;
      onSnapshotCb?.(json.data);
      renderBreakpointsDialogList();
    } else if (selectedKey.startsWith("saved:")) {
      const k = selectedKey.slice("saved:".length);
      const removed = (state.breakpointConfigs || []).find((c) => c.key === k);
      state.breakpointConfigs = (state.breakpointConfigs || []).filter((c) => c.key !== k);
      saveBreakpointConfigsToStorage();
      if (removed?.file && removed?.line) {
        const sk = normalizePathKey(removed.file);
        state.sourceBreakpoints.get(sk)?.delete(removed.line);
        if (state.sourceBreakpoints.get(sk)?.size === 0) state.sourceBreakpoints.delete(sk);
        saveBreakpointsToStorage();
      }
      selectedKey = null;
      onChangedCb?.();
      renderBreakpointsDialogList();
    } else if (selectedKey.startsWith("src:")) {
      const rest = selectedKey.slice("src:".length);
      const lastColon = rest.lastIndexOf(":");
      const sk = rest.slice(0, lastColon);
      const ln = Number.parseInt(rest.slice(lastColon + 1), 10);
      state.sourceBreakpoints.get(sk)?.delete(ln);
      if (state.sourceBreakpoints.get(sk)?.size === 0) state.sourceBreakpoints.delete(sk);
      saveBreakpointsToStorage();
      selectedKey = null;
      onChangedCb?.();
      renderBreakpointsDialogList();
    }
  }
  async function handleKillAll() {
    if (state.activeSession) {
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession.session_id,
          action: "clear_all"
        })
      });
      if (!json.ok) {
        setStatus(json.error?.message || "Kill all failed", true);
        return;
      }
      state.sourceBreakpoints.clear();
      state.breakpointConfigs = [];
      saveBreakpointsToStorage();
      saveBreakpointConfigsToStorage();
      selectedKey = null;
      selectedId = null;
      onSnapshotCb?.(json.data);
      renderBreakpointsDialogList();
    } else {
      state.sourceBreakpoints.clear();
      state.breakpointConfigs = [];
      saveBreakpointsToStorage();
      saveBreakpointConfigsToStorage();
      selectedKey = null;
      selectedId = null;
      onChangedCb?.();
      renderBreakpointsDialogList();
    }
  }
  function initBreakpointsDialog() {
    $("bpDlgAccessRead")?.addEventListener("change", syncAccessControls);
    $("bpDlgAccessWrite")?.addEventListener("change", syncAccessControls);
    $("bpDlgDefineBtn")?.addEventListener("click", () => {
      void handleDefine();
    });
    $("bpDlgKillSelBtn")?.addEventListener("click", () => {
      void handleKillSelected();
    });
    $("bpDlgKillAllBtn")?.addEventListener("click", () => {
      void handleKillAll();
    });
    $("bpDlgCloseBtn")?.addEventListener("click", () => {
      $("breakpointsDialog")?.close();
    });
    $("bpDlgExpr")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        void handleDefine();
      }
    });
    $("bpDlgCond")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        void handleDefine();
      }
    });
    $("bpManageBtn")?.addEventListener("click", () => openBreakpointsDialog());
    window.__mcuOnBreakpointsUpdated = () => {
      const dlg = $("breakpointsDialog");
      if (dlg?.open) renderBreakpointsDialogList();
    };
  }

  // src/commands/registry.ts
  var CommandRegistry = class {
    commands = /* @__PURE__ */ new Map();
    keybindings = [];
    registerCommand(spec) {
      this.commands.set(spec.id, spec);
    }
    get(id) {
      return this.commands.get(id);
    }
    listCommands() {
      return Array.from(this.commands.values());
    }
    execute(id, ...args) {
      const cmd = this.commands.get(id);
      if (!cmd) return void 0;
      return cmd.run(...args);
    }
    registerKeybinding(spec) {
      this.keybindings.push(spec);
    }
    dispatchKeyEvent(e) {
      const key = e.key.toLowerCase();
      for (const kb of this.keybindings) {
        const keyMatch = kb.key.toLowerCase() === key || kb.code !== void 0 && e.code === kb.code;
        if (!keyMatch) continue;
        if (Boolean(kb.ctrl) !== (e.ctrlKey || e.metaKey)) continue;
        if (Boolean(kb.shift) !== e.shiftKey) continue;
        if (Boolean(kb.alt) !== e.altKey) continue;
        if (kb.when && !kb.when(e)) continue;
        e.preventDefault();
        e.stopPropagation();
        this.execute(kb.command);
        return true;
      }
      return false;
    }
    contributeMenu(item) {
      if (item.run && !this.commands.has(item.id)) {
        this.registerCommand({
          id: item.id,
          title: item.label,
          category: item.menuId,
          shortcut: item.shortcut,
          run: item.run
        });
      }
      const container = document.querySelector(`#menu-${item.menuId} [focusgroup]`);
      if (!container) return;
      const children = [item.label];
      if (item.shortcut) {
        children.push(el("span", { class: "hint", "aria-hidden": "true", text: item.shortcut }));
      }
      const btn = el("button", { type: "button", "data-cmd": item.id }, children);
      btn.addEventListener("click", () => {
        closeOpenMenus();
        this.execute(item.id);
      });
      container.appendChild(btn);
    }
    contributeToolbar(item) {
      const bar = document.querySelector(".action-bar");
      if (!bar) return;
      const btn = el("button", {
        id: item.id,
        type: "button",
        class: "btn",
        title: item.title || item.label,
        text: item.label,
        onclick: () => this.execute(item.command)
      });
      bar.appendChild(btn);
    }
    contributePanel(item) {
      const tablist = document.querySelector(".bottom-drawer .tablist");
      const panelsRoot = document.querySelector(".bottom-drawer .tabs");
      if (!tablist || !panelsRoot) return;
      const tabId = `btab-ext-${item.id}`;
      const btn = el("button", {
        type: "button",
        role: "tab",
        id: tabId,
        "aria-selected": "false",
        class: "tab-btn",
        text: item.title
      });
      const panel = el("div", {
        role: "tabpanel",
        "aria-labelledby": tabId,
        class: "tabpanel",
        hidden: ""
      });
      tablist.appendChild(btn);
      panelsRoot.appendChild(panel);
      btn.addEventListener("click", () => {
        tablist.querySelectorAll('[role="tab"]').forEach((t2) => {
          t2.setAttribute("aria-selected", t2 === btn ? "true" : "false");
        });
        panelsRoot.querySelectorAll(':scope > [role="tabpanel"]').forEach((p) => {
          p.hidden = p !== panel;
        });
        item.onShow?.(panel);
      });
    }
  };
  function closeOpenMenus() {
    document.querySelectorAll(".menu-popover").forEach((m) => {
      try {
        if (m.matches(":popover-open")) m.hidePopover();
      } catch {
      }
    });
  }
  var commandRegistry = new CommandRegistry();

  // src/editor/lsp.ts
  var FALLBACK_CPP_KEYWORDS = [
    "uint32_t",
    "uint16_t",
    "uint8_t",
    "int32_t",
    "int16_t",
    "int8_t",
    "float",
    "double",
    "void",
    "bool",
    "char",
    "int",
    "unsigned",
    "signed",
    "volatile",
    "static",
    "const",
    "constexpr",
    "extern",
    "inline",
    "struct",
    "typedef",
    "enum",
    "union",
    "class",
    "namespace",
    "return",
    "sizeof",
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "break",
    "continue",
    "nullptr",
    "NULL",
    "true",
    "false",
    "HAL_OK",
    "HAL_ERROR"
  ];
  var lspClient = {
    ws: null,
    nextId: 1,
    pending: /* @__PURE__ */ new Map(),
    ready: false,
    connecting: false,
    available: false,
    clangdPath: null,
    projectPath: null,
    targetName: null,
    openedUris: /* @__PURE__ */ new Set(),
    changeTimers: /* @__PURE__ */ new Map(),
    uriForPath(filePath) {
      const clean = displayPath(filePath).replace(/\\/g, "/");
      const prefixed = /^[a-zA-Z]:/.test(clean) ? `/${clean}` : clean;
      return `file://${prefixed.split("/").map(encodeURIComponent).join("/").replace(/^\/([a-zA-Z])%3A/, "/$1:")}`;
    },
    pathFromUri(uriStr) {
      if (!uriStr || !uriStr.startsWith("file://")) return "";
      let p = uriStr.slice("file://".length);
      try {
        p = decodeURIComponent(p);
      } catch {
      }
      return p.replace(/^\/([a-zA-Z]:)/, "$1").replace(/\//g, "\\");
    },
    isCppTab(tab) {
      const lang = tab?.model?.getLanguageId?.() || "";
      return lang === "c" || lang === "cpp";
    },
    updateStatusBadge() {
      const pill = $("lspStatus");
      if (!pill) return;
      if (this.ready) {
        pill.textContent = "C/C++: clangd";
        pill.classList.add("lsp-active");
        pill.title = `clangd LSP \u5DF2\u8FDE\u63A5: ${this.clangdPath || ""}`;
      } else if (this.connecting) {
        pill.textContent = "C/C++: LSP\u2026";
        pill.classList.remove("lsp-active");
        pill.title = "\u6B63\u5728\u8FDE\u63A5 clangd LSP\u2026";
      } else {
        pill.textContent = "C/C++: Index";
        pill.classList.remove("lsp-active");
        pill.title = "\u5185\u7F6E cpp_index \u5F15\u64CE\uFF08\u5B89\u88C5 LLVM clangd \u540E\u81EA\u52A8\u5347\u7EA7\u4E3A\u8BED\u4E49\u7EA7 LSP\uFF09";
      }
    },
    disconnect() {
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
        try {
          old.close();
        } catch {
        }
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
    sendRaw(obj) {
      if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return false;
      this.ws.send(JSON.stringify(obj));
      return true;
    },
    notify(method, params) {
      if (!this.ready && method !== "initialized") return;
      this.sendRaw({ jsonrpc: "2.0", method, params });
    },
    request(method, params, timeoutMs = 8e3) {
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
    handleMessage(raw) {
      let msg;
      try {
        msg = JSON.parse(raw);
      } catch {
        return;
      }
      if (msg.id !== void 0 && this.pending.has(msg.id)) {
        const entry = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        clearTimeout(entry.timer);
        if (msg.error) entry.reject(new Error(msg.error.message || "LSP error"));
        else entry.resolve(msg.result);
        return;
      }
      if (msg.method === "textDocument/publishDiagnostics" && msg.params?.uri && window.monaco?.editor) {
        const targetKey = normalizePathKey(this.pathFromUri(msg.params.uri));
        const tab = state.openTabs.find((t2) => normalizePathKey(t2.path) === targetKey);
        if (!tab?.model) return;
        const maxLine = tab.model.getLineCount();
        const markers = (msg.params.diagnostics || []).map((d) => {
          const r = d.range || { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } };
          const sLine = Math.max(1, Math.min((r.start?.line || 0) + 1, maxLine));
          const eLine = Math.max(sLine, Math.min((r.end?.line || 0) + 1, maxLine));
          const sev = d.severity === 1 ? window.monaco.MarkerSeverity.Error : d.severity === 2 ? window.monaco.MarkerSeverity.Warning : d.severity === 4 ? window.monaco.MarkerSeverity.Hint : window.monaco.MarkerSeverity.Info;
          return {
            severity: sev,
            message: d.message || "",
            startLineNumber: sLine,
            startColumn: (r.start?.character || 0) + 1,
            endLineNumber: eLine,
            endColumn: Math.max((r.end?.character || 0) + 1, sLine === eLine ? (r.start?.character || 0) + 2 : 1),
            source: "clangd-lsp"
          };
        });
        window.monaco.editor.setModelMarkers(tab.model, "clangd-lsp", markers);
      }
    },
    async connect(projectPath, targetName) {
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
                publishDiagnostics: {}
              }
            }
          }, 15e3);
          if (this.ws !== ws) return;
          this.notify("initialized", {});
          this.connecting = false;
          this.ready = true;
          this.updateStatusBadge();
          logEvent(`LSP clangd ready (${this.clangdPath || "clangd"}).`, "ok");
          for (const tab of state.openTabs) {
            if (this.isCppTab(tab)) this.didOpen(tab);
          }
        } catch (err) {
          logEvent(`LSP init failed (using cpp_index fallback): ${err?.message || err}`, "info");
          if (this.ws === ws) this.disconnect();
        }
      };
    },
    didOpen(tab) {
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
          text: tab.model.getValue()
        }
      });
    },
    didChange(tab) {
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
          contentChanges: [{ text: tab.model.getValue() }]
        });
      }, 120));
    },
    didSave(tab) {
      if (!this.ready || !this.isCppTab(tab)) return;
      const uri = this.uriForPath(tab.path);
      const pendingTimer = this.changeTimers.get(uri);
      if (pendingTimer) {
        clearTimeout(pendingTimer);
        this.changeTimers.delete(uri);
        tab.lspVersion = (tab.lspVersion || 1) + 1;
        this.notify("textDocument/didChange", {
          textDocument: { uri, version: tab.lspVersion },
          contentChanges: [{ text: tab.model.getValue() }]
        });
      }
      this.notify("textDocument/didSave", { textDocument: { uri } });
    },
    didClose(tab) {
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
    }
  };
  function mapLspCompletionKind(M, lspKind) {
    const K = M.languages.CompletionItemKind;
    const map = {
      1: K.Text,
      2: K.Method,
      3: K.Function,
      4: K.Constructor,
      5: K.Field,
      6: K.Variable,
      7: K.Class,
      8: K.Interface,
      9: K.Module,
      10: K.Property,
      11: K.Unit,
      12: K.Value,
      13: K.Enum,
      14: K.Keyword,
      15: K.Snippet,
      16: K.Color,
      17: K.File,
      18: K.Reference,
      19: K.Folder,
      20: K.EnumMember,
      21: K.Constant,
      22: K.Struct,
      23: K.Event,
      24: K.Operator,
      25: K.TypeParameter
    };
    return map[lspKind] ?? K.Text;
  }
  function lspRangeToMonaco(M, r) {
    return new M.Range(
      (r?.start?.line || 0) + 1,
      (r?.start?.character || 0) + 1,
      (r?.end?.line || 0) + 1,
      (r?.end?.character || 0) + 1
    );
  }
  function lspLocationsToMonaco(M, result) {
    if (!result) return [];
    const arr = Array.isArray(result) ? result : [result];
    const out = [];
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

  // src/project/folderSetup.ts
  var activeOpts = null;
  var items = [];
  var selectedIdx = -1;
  var editingIdx = -1;
  function renderList() {
    const list = $("fsList");
    if (!list) return;
    list.replaceChildren();
    items.forEach((val, idx) => {
      const isSel = idx === selectedIdx;
      const isEdit = idx === editingIdx;
      const row = el("div", {
        class: isSel ? "fsetup-row selected" : "fsetup-row",
        role: "option",
        "aria-selected": isSel ? "true" : "false",
        onclick: () => {
          selectedIdx = idx;
          renderList();
        },
        ondblclick: () => {
          selectedIdx = idx;
          editingIdx = idx;
          renderList();
        }
      });
      if (isEdit) {
        const inp = el("input", {
          type: "text",
          class: "fsetup-row-input mono",
          value: val,
          placeholder: "../path/to/include"
        });
        inp.addEventListener("input", () => {
          items[idx] = inp.value;
        });
        inp.addEventListener("keydown", (e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            items[idx] = inp.value.trim();
            editingIdx = -1;
            renderList();
          } else if (e.key === "Escape") {
            e.preventDefault();
            editingIdx = -1;
            renderList();
          }
        });
        inp.addEventListener("click", (e) => e.stopPropagation());
        row.appendChild(inp);
        window.setTimeout(() => {
          inp.focus();
          inp.select();
        }, 0);
      } else {
        row.appendChild(el("span", {
          class: val ? "fsetup-row-text" : "fsetup-row-text muted",
          text: val || "(\u7A7A\u8DEF\u5F84 \u2014 \u53CC\u51FB\u8F93\u5165\u6216\u70B9\u51FB\u53F3\u4FA7 \u2026 \u6D4F\u89C8\u6587\u4EF6\u5939)",
          title: val
        }));
      }
      const browseBtn = el("button", {
        type: "button",
        class: "btn btn-xs opt-ellipsis-btn",
        text: "\u2026",
        title: "\u6D4F\u89C8\u6587\u4EF6\u5939",
        onclick: async (e) => {
          e.stopPropagation();
          selectedIdx = idx;
          const { json } = await api("/api/dialog/open", {
            method: "POST",
            body: JSON.stringify({
              kind: "folder",
              initial_dir: state.project?.base_dir || void 0,
              base_dir: state.project?.base_dir || void 0
            })
          });
          if (json.ok && !json.data?.cancelled) {
            const chosen = json.data.rel_path || json.data.path || "";
            if (chosen) {
              items[idx] = chosen;
              editingIdx = -1;
              renderList();
            }
          }
        }
      });
      row.appendChild(browseBtn);
      list.appendChild(row);
    });
  }
  function openFolderSetupDialog(opts) {
    const input = document.getElementById(opts.inputId);
    const dlg = $("folderSetupDialog");
    if (!input || !dlg) return;
    activeOpts = opts;
    $("fsetupSubtitle").textContent = opts.subtitle || "Setup Compiler Include Paths:";
    items = (input.value || "").split(";").map((s) => s.trim()).filter(Boolean);
    selectedIdx = items.length ? 0 : -1;
    editingIdx = -1;
    renderList();
    dlg.showModal();
  }
  function initFolderSetupEvents() {
    const dlg = $("folderSetupDialog");
    if (!dlg) return;
    $("fsAddBtn")?.addEventListener("click", () => {
      const insertAt = selectedIdx >= 0 ? selectedIdx + 1 : items.length;
      items.splice(insertAt, 0, "");
      selectedIdx = insertAt;
      editingIdx = insertAt;
      renderList();
    });
    $("fsDelBtn")?.addEventListener("click", () => {
      if (selectedIdx < 0 || selectedIdx >= items.length) return;
      items.splice(selectedIdx, 1);
      editingIdx = -1;
      if (selectedIdx >= items.length) selectedIdx = items.length - 1;
      renderList();
    });
    $("fsUpBtn")?.addEventListener("click", () => {
      if (selectedIdx <= 0 || selectedIdx >= items.length) return;
      editingIdx = -1;
      [items[selectedIdx - 1], items[selectedIdx]] = [items[selectedIdx], items[selectedIdx - 1]];
      selectedIdx -= 1;
      renderList();
    });
    $("fsDownBtn")?.addEventListener("click", () => {
      if (selectedIdx < 0 || selectedIdx >= items.length - 1) return;
      editingIdx = -1;
      [items[selectedIdx + 1], items[selectedIdx]] = [items[selectedIdx], items[selectedIdx + 1]];
      selectedIdx += 1;
      renderList();
    });
    $("fsCancelBtn")?.addEventListener("click", () => dlg.close());
    $("fsOkBtn")?.addEventListener("click", () => {
      if (activeOpts) {
        const input = document.getElementById(activeOpts.inputId);
        if (input) {
          input.value = items.map((s) => s.trim()).filter(Boolean).join(";");
          input.dispatchEvent(new Event("input", { bubbles: true }));
        }
        activeOpts.onApply?.();
      }
      dlg.close();
    });
  }

  // src/project/fileOptions.ts
  var activeCtx = null;
  function triLabel(val) {
    if (val === 1) return "\u542F\u7528";
    if (val === 0) return "\u7981\u7528";
    return "\u9ED8\u8BA4";
  }
  function setTriState(id, rawVal, fallback = 2) {
    const chk = document.getElementById(id);
    if (!chk) return;
    const v = rawVal === 0 || rawVal === 1 || rawVal === 2 ? rawVal : fallback;
    chk.dataset.tristate = String(v);
    chk.checked = v === 1;
    chk.indeterminate = v === 2;
    const label = chk.closest("label");
    const tag = label?.querySelector(".fopt-tri-tag");
    if (tag) tag.textContent = triLabel(v);
    chk.title = `\u5F53\u524D\uFF1A${triLabel(v)}\uFF08\u70B9\u51FB\u5728 \u9ED8\u8BA4 / \u542F\u7528 / \u7981\u7528 \u95F4\u5207\u6362\uFF09`;
  }
  function getTriState(id, fallback = 2) {
    const chk = document.getElementById(id);
    if (!chk) return fallback;
    const v = Number(chk.dataset.tristate);
    return v === 0 || v === 1 || v === 2 ? v : fallback;
  }
  var PROP_TRI_IDS = [
    ["fopt_include_build", "include_in_build", 2],
    ["fopt_always_build", "always_build", 2],
    ["fopt_gen_asm", "generate_assembly_file", 2],
    ["fopt_asm_src", "assemble_assembly_file", 2],
    ["fopt_compr_img", "compr_img", 1]
  ];
  var CCPP_TRI_IDS = [
    ["fopt_c_otime", "optimize_for_time"],
    ["fopt_c_one_elf", "one_elf_section_per_func"],
    ["fopt_c_c99", "c99_mode"],
    ["fopt_c_gnu", "gnu_extensions"],
    ["fopt_c_strict", "strict_ansi"],
    ["fopt_c_enum_int", "enum_is_int"],
    ["fopt_c_plain_ch", "plain_char_is_signed"],
    ["fopt_c_split_ls", "split_ldm_stm"],
    ["fopt_c_ropi", "ropi"],
    ["fopt_c_rwpi", "rwpi"],
    ["fopt_c_thumb", "thumb_mode"],
    ["fopt_c_xo", "execute_only"]
  ];
  function fillRegionSelect(selectId, regions, selectedVal) {
    const sel = $(selectId);
    if (!sel) return;
    sel.replaceChildren(el("option", { value: "0", text: "<default>" }));
    for (const r of regions || []) {
      sel.appendChild(el("option", { value: String(r.value), text: r.label }));
    }
    sel.value = String(selectedVal ?? 0);
  }
  function syncComprImgEnabled() {
    const ft = $("fopt_file_type")?.value;
    const chk = $("fopt_compr_img");
    if (chk) chk.disabled = ft !== "9";
  }
  function updateFileCCppPreview() {
    const pre = $("fopt_c_preview");
    if (!pre) return;
    const flags = [];
    const optim = Number($("fopt_c_optim").value);
    if (optim > 0) {
      flags.push(["", "-O0", "-O1", "-O2", "-O3", "-Obalanced", "-Oz", "-Ofast"][optim] || "");
    }
    const c99 = getTriState("fopt_c_c99");
    if (c99 === 1) flags.push(activeCtx?.useAc6 ? "-std=c99" : "--c99");
    else if (c99 === 0) flags.push("(no-c99)");
    const oneElf = getTriState("fopt_c_one_elf");
    if (oneElf === 1) flags.push(activeCtx?.useAc6 ? "-ffunction-sections" : "--split_sections");
    if (getTriState("fopt_c_otime") === 1) flags.push("-Otime");
    if (getTriState("fopt_c_gnu") === 1) flags.push("--gnu");
    const defs = $("fopt_c_defines").value.split(/[,;\s]+/).filter(Boolean);
    for (const d of defs) flags.push(`-D${d}`);
    const undefs = $("fopt_c_undefines").value.split(/[,;\s]+/).filter(Boolean);
    for (const u of undefs) flags.push(`-U${u}`);
    const incs = $("fopt_c_includes").value.split(";").map((s) => s.trim()).filter(Boolean);
    for (const inc of incs) flags.push(`-I${inc}`);
    const misc = $("fopt_c_misc").value.trim();
    if (misc) flags.push(misc);
    pre.textContent = flags.filter(Boolean).join(" ") || "(\u7EE7\u627F Target \u8BBE\u7F6E)";
  }
  function fillFileOptionsForm(opts, useAc6, romRegions, ramRegions) {
    $("file-options-title").textContent = `Options for File '${opts.file_name || opts.file_path}'`;
    $("foptGroupBadge").textContent = `Group: ${opts.group_name}`;
    $("fopt_path").value = opts.file_path || "";
    $("fopt_file_type").value = String(opts.file_type || "1");
    $("fopt_size").value = opts.exists_on_disk && opts.size_bytes != null ? `${opts.size_bytes} Bytes (${fmtBytes(opts.size_bytes)})` : "\u6587\u4EF6\u4E0D\u5B58\u5728";
    $("fopt_mtime").value = opts.exists_on_disk && opts.last_modified_ms != null ? new Date(opts.last_modified_ms).toLocaleString() : "\u2014";
    $("fopt_stop_exit").value = String(opts.properties?.stop_on_exit_code ?? 11);
    $("fopt_custom_arg").value = opts.properties?.custom_argument || "";
    for (const [id, key, fb] of PROP_TRI_IDS) {
      setTriState(id, opts.properties?.[key], fb);
    }
    syncComprImgEnabled();
    fillRegionSelect("fopt_mem_code", romRegions, opts.properties?.code_const_region ?? 0);
    fillRegionSelect("fopt_mem_zi", ramRegions, opts.properties?.zi_region ?? 0);
    fillRegionSelect("fopt_mem_other", ramRegions, opts.properties?.other_data_region ?? 0);
    const c = opts.c_cpp || {};
    $("fopt_c_defines").value = c.defines || "";
    $("fopt_c_undefines").value = c.undefines || "";
    $("fopt_c_optim").value = String(c.optim ?? 0);
    $("fopt_c_warnings").value = String(c.warnings ?? 0);
    $("fopt_c_v6lang").value = String(c.ac6_c_lang ?? 0);
    $("fopt_c_v6langp").value = String(c.ac6_cpp_lang ?? 0);
    const ac6Row = document.getElementById("foptAc6LangRow");
    if (ac6Row) ac6Row.hidden = !useAc6 && !c.ac6_c_lang && !c.ac6_cpp_lang;
    for (const [id, key] of CCPP_TRI_IDS) {
      setTriState(id, c[key], 2);
    }
    $("fopt_c_includes").value = c.include_paths || "";
    $("fopt_c_misc").value = c.misc_controls || "";
    $("foptStatusMsg").textContent = "";
    updateFileCCppPreview();
  }
  function readFileOptionsForm() {
    const base = activeCtx?.initial || {};
    const properties = {
      ...base.properties || {},
      stop_on_exit_code: Number($("fopt_stop_exit").value),
      custom_argument: $("fopt_custom_arg").value,
      code_const_region: Number($("fopt_mem_code").value) || 0,
      zi_region: Number($("fopt_mem_zi").value) || 0,
      other_data_region: Number($("fopt_mem_other").value) || 0
    };
    for (const [id, key, fb] of PROP_TRI_IDS) {
      properties[key] = getTriState(id, fb);
    }
    const c_cpp = {
      ...base.c_cpp || {},
      optim: Number($("fopt_c_optim").value) || 0,
      warnings: Number($("fopt_c_warnings").value) || 0,
      ac6_c_lang: Number($("fopt_c_v6lang").value) || 0,
      ac6_cpp_lang: Number($("fopt_c_v6langp").value) || 0,
      defines: $("fopt_c_defines").value,
      undefines: $("fopt_c_undefines").value,
      include_paths: $("fopt_c_includes").value,
      misc_controls: $("fopt_c_misc").value
    };
    for (const [id, key] of CCPP_TRI_IDS) {
      c_cpp[key] = getTriState(id, 2);
    }
    return {
      ...base,
      file_path: $("fopt_path").value.trim(),
      file_type: $("fopt_file_type").value,
      properties,
      c_cpp
    };
  }
  async function openFileOptionsDialog(f) {
    if (!state.project?.project_path || !state.activeTarget) {
      logEvent("\u8BF7\u5148\u6253\u5F00 Keil .uvprojx \u5DE5\u7A0B\u3002", "error");
      return;
    }
    const { json } = await api("/api/project/file-options/load", {
      method: "POST",
      body: JSON.stringify({
        project_path: state.project.project_path,
        target: state.activeTarget.name,
        group_name: f.group,
        file_path: f.resolved_path || f.path
      })
    });
    if (!json.ok || !json.data?.options) {
      logEvent(`\u52A0\u8F7D\u6587\u4EF6\u7F16\u8BD1\u9009\u9879\u5931\u8D25: ${json.error?.message || "error"}`, "error");
      return;
    }
    activeCtx = {
      projectPath: state.project.project_path,
      targetName: state.activeTarget.name,
      groupName: f.group,
      oldFilePath: json.data.options.file_path || f.path,
      useAc6: Boolean(json.data.use_ac6),
      initial: json.data.options
    };
    fillFileOptionsForm(
      json.data.options,
      Boolean(json.data.use_ac6),
      json.data.rom_regions || [],
      json.data.ram_regions || []
    );
    $("fopt-tab-props")?.click();
    $("fileOptionsDialog").showModal();
  }
  async function saveFileOptions() {
    if (!activeCtx) return;
    const updated = readFileOptionsForm();
    $("foptStatusMsg").textContent = "\u4FDD\u5B58\u4E2D\u2026";
    markTabSaving(activeCtx.projectPath);
    try {
      const { json } = await api("/api/project/file-options/save", {
        method: "POST",
        body: JSON.stringify({
          project_path: activeCtx.projectPath,
          target: activeCtx.targetName,
          group_name: activeCtx.groupName,
          old_file_path: activeCtx.oldFilePath,
          options: updated
        })
      });
      if (!json.ok) {
        $("foptStatusMsg").textContent = `\u4FDD\u5B58\u5931\u8D25: ${json.error?.message || "error"}`;
        return;
      }
      markProjectConfigSaved();
      if (json.data?.project) {
        state.project = json.data.project;
        state.activeTarget = (state.project.targets || []).find((t2) => t2.name === activeCtx.targetName) || state.project.targets?.[0] || null;
        renderProjectTree();
      }
      $("fileOptionsDialog").close();
      logEvent(`\u5DF2\u4FDD\u5B58\u6587\u4EF6\u7F16\u8BD1\u9009\u9879: ${updated.file_name || updated.file_path}`, "ok");
    } finally {
      unmarkTabSaving(activeCtx.projectPath);
    }
  }
  function resetFileOptionsToDefaults() {
    if (!activeCtx) return;
    $("fopt_stop_exit").value = "11";
    $("fopt_custom_arg").value = "";
    $("fopt_mem_code").value = "0";
    $("fopt_mem_zi").value = "0";
    $("fopt_mem_other").value = "0";
    for (const [id, , fb] of PROP_TRI_IDS) {
      setTriState(id, fb, fb);
    }
    $("fopt_c_defines").value = "";
    $("fopt_c_undefines").value = "";
    $("fopt_c_optim").value = "0";
    $("fopt_c_warnings").value = "0";
    $("fopt_c_v6lang").value = "0";
    $("fopt_c_v6langp").value = "0";
    for (const [id] of CCPP_TRI_IDS) {
      setTriState(id, 2, 2);
    }
    $("fopt_c_includes").value = "";
    $("fopt_c_misc").value = "";
    $("foptStatusMsg").textContent = "\u5DF2\u91CD\u7F6E\u4E3A\u7EE7\u627F Target \u9ED8\u8BA4\u503C\uFF08\u70B9\u51FB OK \u4FDD\u5B58\u751F\u6548\uFF09\u3002";
    updateFileCCppPreview();
  }
  function initFileOptionsEvents() {
    const dlg = $("fileOptionsDialog");
    if (!dlg) return;
    $("foptCancelBtn").addEventListener("click", () => dlg.close());
    $("foptOkBtn").addEventListener("click", () => {
      void saveFileOptions();
    });
    $("foptDefaultsBtn").addEventListener("click", resetFileOptionsToDefaults);
    $("fopt_file_type").addEventListener("change", syncComprImgEnabled);
    $("fopt_c_includes_btn")?.addEventListener("click", () => {
      openFolderSetupDialog({
        inputId: "fopt_c_includes",
        subtitle: "Setup File Compiler Include Paths:",
        onApply: updateFileCCppPreview
      });
    });
    for (const [id] of [...PROP_TRI_IDS.map(([i]) => [i]), ...CCPP_TRI_IDS.map(([i]) => [i])]) {
      const chk = document.getElementById(id);
      if (!chk) continue;
      chk.addEventListener("click", (e) => {
        e.preventDefault();
        const cur = getTriState(id);
        const next = cur === 2 ? 1 : cur === 1 ? 0 : 2;
        setTriState(id, next);
        updateFileCCppPreview();
      });
    }
    for (const id of [
      "fopt_c_defines",
      "fopt_c_undefines",
      "fopt_c_optim",
      "fopt_c_warnings",
      "fopt_c_v6lang",
      "fopt_c_v6langp",
      "fopt_c_includes",
      "fopt_c_misc"
    ]) {
      const node = document.getElementById(id);
      if (node) {
        node.addEventListener("input", updateFileCCppPreview);
        node.addEventListener("change", updateFileCCppPreview);
      }
    }
  }

  // src/project/driverSetup.ts
  function syncDebuggerPresetSelect(dll) {
    const sel = $("opt_d_preset");
    if (!sel) return;
    const match = Array.from(sel.options).find(
      (opt) => opt.value.toLowerCase() === (dll || "").trim().toLowerCase()
    );
    sel.value = match ? match.value : "__custom__";
  }
  function driverTitleForDll(dll) {
    const low = (dll || "").toLowerCase();
    if (low.includes("st-link") || low.includes("stlink")) return ["ST-Link Cortex-M Target Driver Setup", "ST-LINKIII-KEIL_SWO"];
    if (low.includes("jl2cm3") || low.includes("jlink")) return ["J-Link Cortex-M Target Driver Setup", "JL2CM3"];
    if (low.includes("ul2cm3") || low.includes("ulink")) return ["ULINK2/ME Cortex-M Target Driver Setup", "UL2CM3"];
    return ["CMSIS-DAP Cortex-M Target Driver Setup", "CMSIS_AGDI"];
  }
  async function refreshProbeDropdowns() {
    const { json } = await api("/api/probes/list");
    const probes = json.ok && json.data?.probes ? json.data.probes : [];
    state.availableProbes = probes.map((p) => ({ serial: p.serial, identifier: p.identifier }));
    for (const selId of ["opt_live_probe", "eraseProbe"]) {
      const sel = $(selId);
      if (!sel) continue;
      const prev = sel.value;
      sel.replaceChildren();
      for (const p of probes) {
        sel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
      }
      sel.appendChild(el("option", { value: "sim-ide", text: "Simulated STM32H723 (sim-ide)" }));
      if (prev && Array.from(sel.options).some((o) => o.value === prev)) sel.value = prev;
    }
    const tdsSel = $("tds_adapter");
    if (tdsSel) {
      const prev = tdsSel.value;
      tdsSel.replaceChildren(el("option", { value: "Any", text: "Any" }));
      for (const p of probes) {
        tdsSel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
      }
      tdsSel.appendChild(el("option", { value: "sim-ide", text: "Simulated CMSIS-DAP (sim-ide)" }));
      if (prev && Array.from(tdsSel.options).some((o) => o.value === prev)) tdsSel.value = prev;
    }
    logEvent(`Probes refreshed: ${probes.length} hardware + sim-ide.`);
  }
  var tdsState = {
    devices: [],
    selectedDev: -1,
    algorithms: [],
    selectedAlgo: -1
  };
  function defaultDriverSetup() {
    return {
      driver_key: "CMSIS_AGDI",
      raw_reg_string: "",
      debug: {
        adapter_name: "Any",
        serial_no: "Any",
        firmware_version: "",
        swj: true,
        port: "SW",
        max_clock_khz: 5e3,
        auto_detect_devices: true,
        ap_index: 0,
        devices: [],
        connect_mode: "normal",
        reset_mode: "sysresetreq",
        reset_after_connect: true,
        stop_after_reset: false,
        log_debug_accesses: false,
        cache_code: true,
        cache_memory: true,
        verify_code_download: false,
        download_to_flash: false
      },
      trace: {
        core_clock_mhz: "10.0",
        trace_enable: false,
        trace_port: "swo_manchester",
        swo_autodetect: true,
        swo_prescaler: 7,
        swo_clock_mhz: "10.0",
        timestamps_enable: false,
        timestamps_prescaler: 0,
        pc_sampling_enable: false,
        pc_sampling_prescaler: 0,
        trace_events_mask: 31,
        itm_enable_mask: 4294967295,
        itm_privilege_mask: 8
      },
      flash: {
        erase_mode: "erase_sectors",
        program: true,
        verify: true,
        reset_and_run: true,
        ram_start: "0x20000000",
        ram_size: "0x00008000",
        algorithms: []
      },
      pack: { enable_dbgconf: false, stop_on_error: false, dbgconf_path: "", pack_id: "", pack_url: "" }
    };
  }
  function renderTdsDevices() {
    const tbody = $("tdsDevTableBody");
    tbody.replaceChildren();
    if (!tdsState.devices.length) {
      tbody.appendChild(el("tr", {}, [
        el("td", { colspan: "3", class: "muted", text: "No Debug Unit Device found" })
      ]));
      return;
    }
    tdsState.devices.forEach((d, idx) => {
      tbody.appendChild(el("tr", {
        class: idx === tdsState.selectedDev ? "tds-selected" : "",
        onclick: () => {
          tdsState.selectedDev = idx;
          $("tds_dev_id").value = d.idcode || "";
          $("tds_dev_name").value = d.device_name || "";
          $("tds_ap_idx").value = String(d.ir_len ?? 0);
          renderTdsDevices();
        }
      }, [
        el("td", { text: d.idcode || "\u2014" }),
        el("td", { text: d.device_name || "\u2014" }),
        el("td", { text: String(d.ir_len ?? 0) })
      ]));
    });
  }
  function renderTdsAlgorithms() {
    const tbody = $("tdsAlgoTableBody");
    tbody.replaceChildren();
    if (!tdsState.algorithms.length) {
      tbody.appendChild(el("tr", {}, [
        el("td", { colspan: "4", class: "muted", text: "(\u672A\u914D\u7F6E Flash \u7F16\u7A0B\u7B97\u6CD5\uFF0C\u70B9\u51FB Add \u6DFB\u52A0 .FLM)" })
      ]));
      return;
    }
    tdsState.algorithms.forEach((a, idx) => {
      tbody.appendChild(el("tr", {
        class: idx === tdsState.selectedAlgo ? "tds-selected" : "",
        onclick: () => {
          tdsState.selectedAlgo = idx;
          renderTdsAlgorithms();
        }
      }, [
        el("td", { text: a.name || "\u2014" }),
        el("td", { text: a.start || "0x08000000" }),
        el("td", { text: a.size || "0x00100000" }),
        el("td", { class: "muted", text: a.path || "\u2014", title: a.path || "" })
      ]));
    });
  }
  function buildItmGrid(mask) {
    const grid = $("tdsItmGrid");
    grid.replaceChildren();
    for (let i = 0; i < 32; i++) {
      const checked = (mask >>> i & 1) === 1;
      const chk = el("input", {
        type: "checkbox",
        "data-itm": String(i),
        checked: checked ? "" : null,
        onchange: () => {
          let m = 0;
          grid.querySelectorAll("input[data-itm]").forEach((c) => {
            if (c.checked) m |= 1 << Number(c.dataset.itm);
          });
          $("tds_itm_en").value = `0x${(m >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
          updateTdsPreview();
        }
      });
      grid.appendChild(el("label", {}, [chk, String(i)]));
    }
  }
  function updateTdsPreview() {
    const d = readTdsForm();
    const parts = [
      `-X"${d.debug.adapter_name}"`,
      `-U${d.debug.serial_no || "Any"}`,
      `-P${d.debug.port}`,
      `CLK=${d.debug.max_clock_khz}kHz`,
      `CONN=${d.debug.connect_mode}`,
      `RST=${d.debug.reset_mode}`,
      `ERASE=${d.flash.erase_mode}`,
      `ALGOS=${d.flash.algorithms.length}`
    ];
    $("tdsRegPreview").textContent = `${d.driver_key}: ${parts.join(" ")}`;
  }
  function fillTdsForm(setup) {
    const def = defaultDriverSetup();
    const s = setup || def;
    const d = s.debug || def.debug;
    const t2 = s.trace || def.trace;
    const f = s.flash || def.flash;
    const p = s.pack || def.pack;
    const [title, key] = driverTitleForDll($("opt_d_pmon").value);
    $("driver-setup-title").textContent = title;
    $("tdsDriverKeyTag").textContent = key;
    $("tds_adapter").value = Array.from($("tds_adapter").options).some((o) => o.value === d.adapter_name) ? d.adapter_name : "Any";
    $("tds_serial").value = d.serial_no || "Any";
    $("tds_fw_ver").value = d.firmware_version || "";
    $("tds_swj").checked = Boolean(d.swj);
    $("tds_port").value = (d.port || "SW").toUpperCase() === "JTAG" ? "JTAG" : "SW";
    const clkStr = String(d.max_clock_khz || 5e3);
    $("tds_clock").value = Array.from($("tds_clock").options).some((o) => o.value === clkStr) ? clkStr : "5000";
    $("tds_auto_dev").checked = d.auto_detect_devices !== false;
    $("tds_manual_dev").checked = d.auto_detect_devices === false;
    $("tds_ap_idx").value = String(d.ap_index ?? 0);
    $("tds_connect").value = d.connect_mode || "normal";
    $("tds_reset").value = d.reset_mode || "sysresetreq";
    $("tds_reset_after_conn").checked = Boolean(d.reset_after_connect);
    $("tds_stop_after_reset").checked = Boolean(d.stop_after_reset);
    $("tds_log_access").checked = Boolean(d.log_debug_accesses);
    $("tds_cache_code").checked = Boolean(d.cache_code);
    $("tds_cache_mem").checked = Boolean(d.cache_memory);
    $("tds_verify_dl").checked = Boolean(d.verify_code_download);
    $("tds_dl_flash").checked = Boolean(d.download_to_flash);
    tdsState.devices = structuredClone(d.devices || []);
    tdsState.selectedDev = tdsState.devices.length ? 0 : -1;
    renderTdsDevices();
    $("tds_tr_core_clk").value = t2.core_clock_mhz || "10.0";
    $("tds_tr_enable").checked = Boolean(t2.trace_enable);
    $("tds_tr_port").value = t2.trace_port || "swo_manchester";
    $("tds_tr_swo_auto").checked = Boolean(t2.swo_autodetect);
    $("tds_tr_swo_pre").value = String(t2.swo_prescaler ?? 7);
    $("tds_tr_swo_clk").value = t2.swo_clock_mhz || "10.0";
    $("tds_tr_ts_en").checked = Boolean(t2.timestamps_enable);
    $("tds_tr_ts_pre").value = String(t2.timestamps_prescaler ?? 0);
    $("tds_tr_pc_en").checked = Boolean(t2.pc_sampling_enable);
    $("tds_tr_pc_pre").value = String(t2.pc_sampling_prescaler ?? 0);
    const ev = t2.trace_events_mask ?? 31;
    $("tds_ev_cpi").checked = (ev & 1) !== 0;
    $("tds_ev_exc").checked = (ev & 2) !== 0;
    $("tds_ev_sleep").checked = (ev & 4) !== 0;
    $("tds_ev_lsu").checked = (ev & 8) !== 0;
    $("tds_ev_fold").checked = (ev & 16) !== 0;
    $("tds_ev_exctrc").checked = (ev & 32) !== 0;
    const itmMask = (t2.itm_enable_mask ?? 4294967295) >>> 0;
    $("tds_itm_en").value = `0x${itmMask.toString(16).toUpperCase().padStart(8, "0")}`;
    $("tds_itm_priv").value = `0x${((t2.itm_privilege_mask ?? 8) >>> 0).toString(16).toUpperCase().padStart(2, "0")}`;
    buildItmGrid(itmMask);
    $("tds_fl_full").checked = f.erase_mode === "erase_full_chip";
    $("tds_fl_sect").checked = f.erase_mode === "erase_sectors";
    $("tds_fl_none").checked = f.erase_mode === "do_not_erase";
    $("tds_fl_prog").checked = Boolean(f.program);
    $("tds_fl_verify").checked = Boolean(f.verify);
    $("tds_fl_reset").checked = Boolean(f.reset_and_run);
    $("tds_ram_start").value = f.ram_start || "0x20000000";
    $("tds_ram_size").value = f.ram_size || "0x00008000";
    tdsState.algorithms = structuredClone(f.algorithms || []);
    tdsState.selectedAlgo = tdsState.algorithms.length ? 0 : -1;
    $("tdsFlmPicker").hidden = true;
    renderTdsAlgorithms();
    $("tds_pk_en").checked = Boolean(p.enable_dbgconf);
    $("tds_pk_stop").checked = Boolean(p.stop_on_error);
    $("tds_pk_dbgconf").value = p.dbgconf_path || "";
    $("tds_pk_id").value = p.pack_id || state.targetOptions?.device?.pack_id || "";
    $("tds_pk_url").value = p.pack_url || state.targetOptions?.device?.pack_url || "";
    updateTdsPreview();
  }
  function readTdsForm() {
    let ev = 0;
    if ($("tds_ev_cpi").checked) ev |= 1;
    if ($("tds_ev_exc").checked) ev |= 2;
    if ($("tds_ev_sleep").checked) ev |= 4;
    if ($("tds_ev_lsu").checked) ev |= 8;
    if ($("tds_ev_fold").checked) ev |= 16;
    if ($("tds_ev_exctrc").checked) ev |= 32;
    const itmEn = Number.parseInt($("tds_itm_en").value.trim(), 16) >>> 0;
    const itmPriv = Number.parseInt($("tds_itm_priv").value.trim(), 16) >>> 0;
    const eraseMode = $("tds_fl_full").checked ? "erase_full_chip" : $("tds_fl_none").checked ? "do_not_erase" : "erase_sectors";
    return {
      driver_key: $("tdsDriverKeyTag").textContent || "CMSIS_AGDI",
      raw_reg_string: state.targetOptions?.debug?.driver_setup?.raw_reg_string || "",
      debug: {
        adapter_name: $("tds_adapter").value || "Any",
        serial_no: $("tds_serial").value.trim() || "Any",
        firmware_version: $("tds_fw_ver").value.trim(),
        swj: $("tds_swj").checked,
        port: $("tds_port").value || "SW",
        max_clock_khz: Number($("tds_clock").value) || 5e3,
        auto_detect_devices: $("tds_auto_dev").checked,
        ap_index: Number.parseInt($("tds_ap_idx").value.trim(), 16) || 0,
        devices: structuredClone(tdsState.devices),
        connect_mode: $("tds_connect").value || "normal",
        reset_mode: $("tds_reset").value || "sysresetreq",
        reset_after_connect: $("tds_reset_after_conn").checked,
        stop_after_reset: $("tds_stop_after_reset").checked,
        log_debug_accesses: $("tds_log_access").checked,
        cache_code: $("tds_cache_code").checked,
        cache_memory: $("tds_cache_mem").checked,
        verify_code_download: $("tds_verify_dl").checked,
        download_to_flash: $("tds_dl_flash").checked
      },
      trace: {
        core_clock_mhz: $("tds_tr_core_clk").value.trim() || "10.0",
        trace_enable: $("tds_tr_enable").checked,
        trace_port: $("tds_tr_port").value || "swo_manchester",
        swo_autodetect: $("tds_tr_swo_auto").checked,
        swo_prescaler: Number($("tds_tr_swo_pre").value) || 7,
        swo_clock_mhz: $("tds_tr_swo_clk").value.trim() || "10.0",
        timestamps_enable: $("tds_tr_ts_en").checked,
        timestamps_prescaler: Number($("tds_tr_ts_pre").value) || 0,
        pc_sampling_enable: $("tds_tr_pc_en").checked,
        pc_sampling_prescaler: Number($("tds_tr_pc_pre").value) || 0,
        trace_events_mask: ev,
        itm_enable_mask: Number.isFinite(itmEn) ? itmEn : 4294967295,
        itm_privilege_mask: Number.isFinite(itmPriv) ? itmPriv : 8
      },
      flash: {
        erase_mode: eraseMode,
        program: $("tds_fl_prog").checked,
        verify: $("tds_fl_verify").checked,
        reset_and_run: $("tds_fl_reset").checked,
        ram_start: $("tds_ram_start").value.trim() || "0x20000000",
        ram_size: $("tds_ram_size").value.trim() || "0x00008000",
        algorithms: structuredClone(tdsState.algorithms)
      },
      pack: {
        enable_dbgconf: $("tds_pk_en").checked,
        stop_on_error: $("tds_pk_stop").checked,
        dbgconf_path: $("tds_pk_dbgconf").value.trim(),
        pack_id: $("tds_pk_id").value.trim(),
        pack_url: $("tds_pk_url").value.trim()
      }
    };
  }
  async function openDriverSetup(initialTabId = "tds-tab-debug") {
    if (!state.targetOptions) return;
    await refreshProbeDropdowns();
    fillTdsForm(state.targetOptions.debug.driver_setup);
    activateTab(initialTabId);
    $("driverSetupDialog").showModal();
  }
  function initDriverSetupEvents() {
    $("tdsCancelBtn").addEventListener("click", () => {
      $("driverSetupDialog").returnValue = "";
      $("driverSetupDialog").close();
    });
    $("tdsOkBtn").addEventListener("click", () => {
      if (state.targetOptions) {
        state.targetOptions.debug.driver_setup = readTdsForm();
        $("optStatusMsg").textContent = "Target Driver Setup \u5DF2\u66F4\u65B0\uFF08\u70B9\u51FB OK \u4FDD\u5B58\u5230 .uvoptx\uFF09\u3002";
      }
      $("driverSetupDialog").returnValue = "";
      $("driverSetupDialog").close();
    });
    $("tds_refresh_adapters_btn").addEventListener("click", refreshProbeDropdowns);
    $("tds_detect_btn").addEventListener("click", async () => {
      const serial = $("tds_adapter").value === "Any" ? $("tds_serial").value.trim() : $("tds_adapter").value;
      const { json } = await api("/api/probes/detect", {
        method: "POST",
        body: JSON.stringify({
          serial: serial || "Any",
          protocol: $("tds_port").value || "SW",
          speed_khz: Number($("tds_clock").value) || 5e3
        })
      });
      if (!json.ok) {
        $("tds_fw_ver").value = "\u63A2\u6D4B\u5931\u8D25";
        return;
      }
      const rep = json.data;
      $("tds_fw_ver").value = rep.firmware_version || rep.error || "";
      if (rep.serial && rep.probe_found) $("tds_serial").value = rep.serial;
      if (rep.devices?.length) {
        tdsState.devices = rep.devices.map((x) => ({ idcode: x.idcode, device_name: x.device_name, ir_len: x.ap_index || 0 }));
        tdsState.selectedDev = 0;
        renderTdsDevices();
      }
      updateTdsPreview();
    });
    $("tds_dev_add_btn").addEventListener("click", () => {
      const id = $("tds_dev_id").value.trim() || "0x6BA02477";
      const name = $("tds_dev_name").value.trim() || "ARM CoreSight SW-DP";
      const ap = Number.parseInt($("tds_ap_idx").value.trim(), 10) || 0;
      tdsState.devices.push({ idcode: id, device_name: name, ir_len: ap });
      tdsState.selectedDev = tdsState.devices.length - 1;
      renderTdsDevices();
      updateTdsPreview();
    });
    $("tds_dev_del_btn").addEventListener("click", () => {
      if (tdsState.selectedDev >= 0 && tdsState.selectedDev < tdsState.devices.length) {
        tdsState.devices.splice(tdsState.selectedDev, 1);
        tdsState.selectedDev = tdsState.devices.length ? 0 : -1;
        renderTdsDevices();
        updateTdsPreview();
      }
    });
    $("tds_dev_upd_btn").addEventListener("click", () => {
      if (tdsState.selectedDev >= 0 && tdsState.selectedDev < tdsState.devices.length) {
        tdsState.devices[tdsState.selectedDev] = {
          idcode: $("tds_dev_id").value.trim(),
          device_name: $("tds_dev_name").value.trim(),
          ir_len: Number.parseInt($("tds_ap_idx").value.trim(), 10) || 0
        };
        renderTdsDevices();
        updateTdsPreview();
      }
    });
    $("tds_dev_up_btn").addEventListener("click", () => {
      const i = tdsState.selectedDev;
      if (i > 0) {
        [tdsState.devices[i - 1], tdsState.devices[i]] = [tdsState.devices[i], tdsState.devices[i - 1]];
        tdsState.selectedDev = i - 1;
        renderTdsDevices();
      }
    });
    $("tds_dev_down_btn").addEventListener("click", () => {
      const i = tdsState.selectedDev;
      if (i >= 0 && i < tdsState.devices.length - 1) {
        [tdsState.devices[i], tdsState.devices[i + 1]] = [tdsState.devices[i + 1], tdsState.devices[i]];
        tdsState.selectedDev = i + 1;
        renderTdsDevices();
      }
    });
    $("tds_itm_all_btn").addEventListener("click", () => {
      $("tds_itm_en").value = "0xFFFFFFFF";
      buildItmGrid(4294967295);
      updateTdsPreview();
    });
    $("tds_itm_none_btn").addEventListener("click", () => {
      $("tds_itm_en").value = "0x00000000";
      buildItmGrid(0);
      updateTdsPreview();
    });
    $("tds_algo_add_btn").addEventListener("click", async () => {
      const dev = $("opt_device").value.trim() || "";
      const { json } = await api(`/api/project/flm?device=${encodeURIComponent(dev)}`);
      const sel = $("tds_flm_select");
      sel.replaceChildren();
      const algos = json.ok && json.data?.algorithms ? json.data.algorithms : [];
      for (const a of algos) {
        sel.appendChild(el("option", { value: JSON.stringify(a), text: `${a.name} (${a.size})` }));
      }
      if (!algos.length) sel.appendChild(el("option", { value: "", text: "(\u672A\u627E\u5230 .FLM \u6587\u4EF6)" }));
      $("tdsFlmPicker").hidden = false;
    });
    $("tds_flm_cancel_btn").addEventListener("click", () => {
      $("tdsFlmPicker").hidden = true;
    });
    $("tds_flm_confirm_btn").addEventListener("click", () => {
      const raw = $("tds_flm_select").value;
      if (!raw) return;
      try {
        tdsState.algorithms.push(JSON.parse(raw));
        tdsState.selectedAlgo = tdsState.algorithms.length - 1;
        renderTdsAlgorithms();
        $("tdsFlmPicker").hidden = true;
        updateTdsPreview();
      } catch {
      }
    });
    $("tds_algo_rem_btn").addEventListener("click", () => {
      if (tdsState.selectedAlgo >= 0 && tdsState.selectedAlgo < tdsState.algorithms.length) {
        tdsState.algorithms.splice(tdsState.selectedAlgo, 1);
        tdsState.selectedAlgo = tdsState.algorithms.length ? 0 : -1;
        renderTdsAlgorithms();
        updateTdsPreview();
      }
    });
    const runDbgConfAction = async (dryRun) => {
      const path = $("tds_pk_dbgconf").value.trim();
      const outEl = $("tds_pk_output");
      if (!path) {
        outEl.textContent = "\u8BF7\u5148\u586B\u5199 .dbgconf \u6587\u4EF6\u8DEF\u5F84\u3002";
        return;
      }
      const chip = state.activeTarget?.device || $("opt_device")?.value.trim() || "STM32H723VGTx";
      const stopOnError = $("tds_pk_stop").checked;
      outEl.textContent = dryRun ? "\u6B63\u5728\u9884\u89C8 .dbgconf\u2026" : "\u6B63\u5728\u6267\u884C .dbgconf\u2026";
      const { json } = await api("/api/debug/dbgconf/run", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession?.session_id || void 0,
          path,
          chip,
          stop_on_error: stopOnError,
          dry_run: dryRun
        })
      });
      if (!json.ok) {
        outEl.textContent = `\u5931\u8D25: ${json.error?.code || ""} ${json.error?.message || "unknown"}`;
        return;
      }
      const rep = json.data;
      const lines = [
        `${rep.dry_run ? "[DRY-RUN]" : "[APPLIED]"} ${rep.chip} \xB7 writes=${rep.applied_writes} \xB7 errors=${rep.errors?.length || 0}`,
        ...(rep.actions || []).slice(0, 30).map(
          (a) => `  L${a.line} ${a.kind} ${a.target}${a.address != null ? ` @0x${a.address.toString(16)}` : ""}${a.value != null ? `=0x${a.value.toString(16)}` : ""}${a.error ? ` ERR:${a.error}` : ""}`
        )
      ];
      outEl.textContent = lines.join("\n");
    };
    $("tds_pk_preview_btn")?.addEventListener("click", () => runDbgConfAction(true));
    $("tds_pk_run_btn")?.addEventListener("click", () => runDbgConfAction(false));
    for (const id of ["tds_adapter", "tds_serial", "tds_port", "tds_clock", "tds_connect", "tds_reset", "tds_fl_full", "tds_fl_sect", "tds_fl_none"]) {
      const node = $(id);
      if (node) {
        node.addEventListener("change", updateTdsPreview);
        node.addEventListener("input", updateTdsPreview);
      }
    }
  }

  // src/core/workspaceMemory.ts
  var MAX_RECENT_PROJECTS = 10;
  var SAVE_DEBOUNCE_MS = 300;
  var cachedState = {
    lastProject: null,
    recentProjects: [],
    workspaces: {}
  };
  var isRestoring = false;
  var saveTimer = null;
  function normalizeProjectKey(p) {
    return p.trim().replace(/\\/g, "/");
  }
  async function loadWorkspaceMemory() {
    try {
      const { json } = await api("/api/workspace/state");
      if (json.ok && json.data) {
        cachedState = {
          lastProject: json.data.lastProject || null,
          recentProjects: Array.isArray(json.data.recentProjects) ? json.data.recentProjects : [],
          workspaces: json.data.workspaces && typeof json.data.workspaces === "object" ? json.data.workspaces : {}
        };
      }
    } catch {
    }
    return cachedState;
  }
  function getSavedWorkspace(projectPath) {
    const key = normalizeProjectKey(projectPath);
    return cachedState.workspaces[key] || null;
  }
  function getSavedIocBinding(projectPath, targetName) {
    const entry = getSavedWorkspace(projectPath);
    if (!entry?.iocBindings) return null;
    const key = (targetName || "__default__").trim();
    return entry.iocBindings[key] || entry.iocBindings.__default__ || null;
  }
  function setSavedIocBinding(projectPath, targetName, iocPath) {
    const pkey = normalizeProjectKey(projectPath);
    if (!pkey) return;
    const tkey = (targetName || "__default__").trim();
    const prev = cachedState.workspaces[pkey] || {
      openFiles: [],
      activeFile: null,
      activeTarget: targetName || null,
      watch1: [],
      watch2: []
    };
    const nextBindings = { ...prev.iocBindings || {} };
    if (iocPath.trim()) nextBindings[tkey] = iocPath.trim();
    else delete nextBindings[tkey];
    cachedState = {
      ...cachedState,
      workspaces: {
        ...cachedState.workspaces,
        [pkey]: {
          ...prev,
          iocBindings: nextBindings
        }
      }
    };
    scheduleSaveWorkspaceMemory();
  }
  function buildSnapshot() {
    const projPath = state.project?.project_path;
    if (!projPath) return null;
    const key = normalizeProjectKey(projPath);
    const recent = [key, ...cachedState.recentProjects.filter((p) => normalizeProjectKey(p) !== key)].slice(
      0,
      MAX_RECENT_PROJECTS
    );
    const udpRemoteEl = document.getElementById("scopeUdpRemote");
    const udpBindEl = document.getElementById("scopeUdpBind");
    const rawChip = state.runConfig.chip?.trim() || "";
    const targetDevice = state.activeTarget?.device?.trim() || "";
    const existing = cachedState.workspaces[key];
    const entry = {
      openFiles: state.openTabs.filter((t2) => t2.kind !== "scope").map((t2) => t2.path),
      activeFile: state.activeTabPath && state.activeTabPath !== "__studio_scope__" ? state.activeTabPath : null,
      activeTarget: state.activeTarget?.name || null,
      watch1: state.watch1.map((w) => w.path || w.name),
      watch2: state.watch2.map((w) => w.path || w.name),
      whitelistPath: state.runConfig.whitelist_path?.trim() || null,
      chip: rawChip && rawChip !== targetDevice ? rawChip : null,
      iocBindings: existing?.iocBindings ? { ...existing.iocBindings } : void 0,
      scopeUdpRemote: udpRemoteEl?.value.trim() || null,
      scopeUdpBind: udpBindEl?.value.trim() || null
    };
    cachedState = {
      lastProject: key,
      recentProjects: recent,
      workspaces: {
        ...cachedState.workspaces,
        [key]: entry
      }
    };
    return cachedState;
  }
  async function flushSave() {
    const snapshot = buildSnapshot();
    if (!snapshot) return;
    try {
      await api("/api/workspace/state", {
        method: "POST",
        body: JSON.stringify(snapshot)
      });
    } catch {
    }
  }
  function scheduleSaveWorkspaceMemory() {
    if (isRestoring || !state.project?.project_path) return;
    if (saveTimer !== null) {
      window.clearTimeout(saveTimer);
    }
    saveTimer = window.setTimeout(() => {
      saveTimer = null;
      void flushSave();
    }, SAVE_DEBOUNCE_MS);
  }
  async function saveWorkspaceMemoryNow() {
    if (saveTimer !== null) {
      window.clearTimeout(saveTimer);
      saveTimer = null;
    }
    await flushSave();
  }
  async function restoreWorkspaceEntry(entry, deps) {
    const remoteEl = document.getElementById("scopeUdpRemote");
    const bindEl = document.getElementById("scopeUdpBind");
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
        }
      }
      if (entry.activeFile && state.openTabs.some((t2) => t2.path === entry.activeFile)) {
        deps.setActiveTab(entry.activeFile);
      }
    } finally {
      isRestoring = false;
    }
  }

  // src/project/options.ts
  function fillStudioRunConfigInputs() {
    const eff = resolveEffectiveRunConfig();
    const cfg = state.runConfig;
    const probeSel = $("opt_live_probe");
    if (probeSel) {
      const desired = cfg.probe_serial || eff.probe_serial;
      if (desired && Array.from(probeSel.options).some((o) => o.value === desired)) {
        probeSel.value = desired;
      }
    }
    if ($("opt_live_debug_mode")) $("opt_live_debug_mode").value = state.debugStartMode === "halt" ? "halt" : "live";
    if ($("opt_live_reset_on_connect")) $("opt_live_reset_on_connect").checked = eff.reset_on_connect !== false;
    if ($("opt_live_chip")) $("opt_live_chip").value = cfg.chip || state.activeTarget?.device || eff.chip || "";
    if ($("opt_live_elf")) $("opt_live_elf").value = cfg.elf_path || "";
    if ($("opt_live_wl")) $("opt_live_wl").value = cfg.whitelist_path ?? "";
    const isUvprojx = Boolean(state.project?.project_path?.toLowerCase().endsWith(".uvprojx"));
    const beSel = $("opt_fl_backend");
    if (beSel) {
      const uv4Opt = beSel.querySelector('option[value="uv4"]');
      if (uv4Opt) uv4Opt.disabled = !isUvprojx;
      beSel.value = isUvprojx && cfg.flash_backend === "uv4" ? "uv4" : "probe_rs";
    }
    const clkSel = $("opt_fl_clock");
    if (clkSel) {
      const desired = String(eff.flash_clock_khz || 5e3);
      if (!Array.from(clkSel.options).some((o) => o.value === desired)) {
        clkSel.appendChild(el("option", { value: desired, text: `${desired} kHz` }));
      }
      clkSel.value = desired;
    }
    if ($("opt_fl_erase_mode")) $("opt_fl_erase_mode").value = eff.flash_erase_mode || "erase_sectors";
    if ($("opt_fl_preverify")) $("opt_fl_preverify").checked = Boolean(cfg.flash_preverify);
    if ($("opt_fl_verify")) $("opt_fl_verify").checked = eff.flash_verify !== false;
    if ($("opt_fl_reset")) $("opt_fl_reset").checked = eff.flash_reset_and_run !== false;
    if ($("opt_fl_flm")) $("opt_fl_flm").value = cfg.flash_flm || "";
    if ($("opt_fl_dbgconf")) $("opt_fl_dbgconf").value = cfg.flash_dbgconf || "";
    if ($("opt_fl_dbgconf_stop")) $("opt_fl_dbgconf_stop").checked = Boolean(cfg.flash_dbgconf_stop);
  }
  function readStudioRunConfigInputs() {
    const mode = $("opt_live_debug_mode")?.value === "halt" ? "halt" : "live";
    state.debugStartMode = mode;
    state.runConfig = {
      probe_serial: $("opt_live_probe")?.value || "",
      chip: $("opt_live_chip")?.value.trim() || "",
      elf_path: $("opt_live_elf")?.value.trim() || "",
      whitelist_path: $("opt_live_wl")?.value.trim() || "",
      debug_mode: mode,
      reset_on_connect: Boolean($("opt_live_reset_on_connect")?.checked),
      flash_backend: $("opt_fl_backend")?.value === "uv4" ? "uv4" : "probe_rs",
      flash_clock_khz: Number($("opt_fl_clock")?.value) || 5e3,
      flash_erase_mode: $("opt_fl_erase_mode")?.value || "erase_sectors",
      flash_preverify: Boolean($("opt_fl_preverify")?.checked),
      flash_verify: Boolean($("opt_fl_verify")?.checked),
      flash_reset_and_run: Boolean($("opt_fl_reset")?.checked),
      flash_flm: $("opt_fl_flm")?.value.trim() || "",
      flash_dbgconf: $("opt_fl_dbgconf")?.value.trim() || "",
      flash_dbgconf_stop: Boolean($("opt_fl_dbgconf_stop")?.checked)
    };
    saveRunConfig();
    scheduleSaveWorkspaceMemory();
    syncDebugModeUi();
  }
  function renderMemRows(tbodyId, areas, isRam, selectedSlot) {
    const tbody = $(tbodyId);
    tbody.replaceChildren();
    areas.forEach((slot, idx) => {
      const enChk = el("input", { type: "checkbox", "data-idx": String(idx), checked: slot.enabled ? "" : null });
      const startInp = el("input", { type: "text", value: slot.start || "", "data-idx": String(idx) });
      const sizeInp = el("input", { type: "text", value: slot.size || "", "data-idx": String(idx) });
      const lastCell = el("td", {});
      if (isRam) {
        lastCell.appendChild(el("input", { type: "checkbox", "data-noinit": String(idx), checked: slot.no_init ? "" : null, title: "NoInit" }));
      } else {
        lastCell.appendChild(el("input", { type: "radio", name: "opt_rom_startup", value: String(idx), checked: selectedSlot === idx ? "" : null, title: "Startup" }));
      }
      tbody.appendChild(el("tr", {}, [
        el("td", {}, [enChk]),
        el("td", { text: `${slot.label}${slot.is_on_chip ? "" : "*"}` }),
        el("td", {}, [startInp]),
        el("td", {}, [sizeInp]),
        lastCell
      ]));
    });
  }
  function updateControlPreviews() {
    const useAc6 = $("opt_use_ac6").value === "1";
    const cFlags = [];
    const optVal = Number($("opt_c_optim").value);
    if (useAc6) {
      cFlags.push("-target=arm-arm-none-eabi", ["-O0", "-O0", "-O1", "-O2", "-O3", "-Obalanced", "-Oz", "-Ofast"][optVal] || "-O1");
      if ($("opt_c_c99").checked) cFlags.push("-std=c99");
      if ($("opt_c_one_elf").checked) cFlags.push("-ffunction-sections");
    } else {
      if ($("opt_c_c99").checked) cFlags.push("--c99");
      if (optVal >= 1 && optVal <= 4) cFlags.push(`-O${optVal - 1}`);
      if ($("opt_c_otime").checked) cFlags.push("-Otime");
      if ($("opt_c_one_elf").checked) cFlags.push("--split_sections");
      if ($("opt_c_gnu").checked) cFlags.push("--gnu");
    }
    const defs = $("opt_c_defines").value.split(/[,;\s]+/).filter(Boolean);
    for (const d of defs) cFlags.push(`-D${d}`);
    const incs = $("opt_c_includes").value.split(";").map((s) => s.trim()).filter(Boolean);
    for (const inc of incs) cFlags.push(`-I${inc}`);
    if ($("opt_c_misc").value.trim()) cFlags.push($("opt_c_misc").value.trim());
    $("opt_c_preview").textContent = cFlags.filter(Boolean).join(" ");
    const aFlags = [];
    if ($("opt_a_thumb").checked) aFlags.push("--thumb");
    if ($("opt_a_interw").checked) aFlags.push("--apcs=interwork");
    if ($("opt_a_defines").value.trim()) aFlags.push(`--pd "${$("opt_a_defines").value.trim()}"`);
    if ($("opt_a_misc").value.trim()) aFlags.push($("opt_a_misc").value.trim());
    $("opt_a_preview").textContent = aFlags.join(" ") || "(default)";
    const lFlags = [];
    if ($("opt_l_umf").checked) lFlags.push("--scatter <auto from Target dialog>");
    else if ($("opt_l_scatter").value.trim()) lFlags.push(`--scatter "${$("opt_l_scatter").value.trim()}"`);
    if ($("opt_l_ro_base").value.trim()) lFlags.push(`--ro-base ${$("opt_l_ro_base").value.trim()}`);
    if ($("opt_l_rw_base").value.trim()) lFlags.push(`--rw-base ${$("opt_l_rw_base").value.trim()}`);
    if ($("opt_l_repfail").checked) lFlags.push("--strict");
    if ($("opt_l_disabled_warn").value.trim()) lFlags.push(`--diag_suppress=${$("opt_l_disabled_warn").value.trim()}`);
    if ($("opt_l_misc").value.trim()) lFlags.push($("opt_l_misc").value.trim());
    $("opt_l_preview").textContent = lFlags.join(" ") || "(default)";
  }
  function fillOptionsForm(o) {
    state.targetOptions = o;
    $("target-options-title").textContent = `Options for Target '${o.target_name}'`;
    $("optProjectPath").textContent = o.project_path.split(/[\\/]/).pop() || o.project_path;
    $("optStatusMsg").textContent = "";
    $("opt_device").value = o.device.device || "";
    $("opt_vendor").value = o.device.vendor || "";
    $("opt_pack_id").value = o.device.pack_id || "";
    $("opt_pack_url").value = o.device.pack_url || "";
    $("opt_toolset_name").value = o.device.toolset_name || "";
    $("opt_compiler_used").value = o.device.compiler_used || "";
    $("opt_cpu").value = o.device.cpu || "";
    $("opt_xtal_mhz").value = o.target.xtal_mhz || "";
    $("opt_os").value = String(o.target.operating_system ?? 0);
    $("opt_svd_file").value = o.target.svd_file || "";
    $("opt_use_custom_svd").checked = Boolean(o.target.use_custom_svd);
    $("opt_use_ac6").value = o.device.use_ac6 ? "1" : "0";
    $("opt_uLtcg").checked = Boolean(o.target.cross_module_optim);
    $("opt_useUlib").checked = Boolean(o.target.use_microlib);
    $("opt_big_endian").checked = Boolean(o.target.big_endian);
    $("opt_fpu").value = String(o.target.fpu_mode ?? 0);
    renderMemRows("optRomTableBody", o.target.rom_areas, false, o.target.rom_startup_slot);
    renderMemRows("optRamTableBody", o.target.ram_areas, true, o.target.ram_default_slot);
    $("opt_output_dir").value = o.output.output_dir || "";
    $("opt_output_name").value = o.output.output_name || "";
    $("opt_hex_format").value = String(o.output.hex_format ?? 1);
    $("opt_create_exe").checked = Boolean(o.output.create_executable);
    $("opt_create_lib").checked = Boolean(o.output.create_lib);
    $("opt_debug_info").checked = Boolean(o.output.debug_info);
    $("opt_browse_info").checked = Boolean(o.output.browse_info);
    $("opt_create_hex").checked = Boolean(o.output.create_hex);
    $("opt_merge_32k").checked = Boolean(o.output.merge_32k);
    $("opt_create_batch").checked = Boolean(o.output.create_batch_file);
    $("opt_listing_path").value = o.listing.listing_path || "";
    $("opt_gen_listings").checked = Boolean(o.listing.generate_listings);
    $("opt_asm_listing").checked = Boolean(o.listing.asm_listing);
    $("opt_asm_xref").checked = Boolean(o.listing.asm_xref);
    $("opt_c_listing").checked = Boolean(o.listing.c_listing);
    $("opt_preproc_listing").checked = Boolean(o.listing.preproc_listing);
    $("opt_lnk_listing").checked = Boolean(o.listing.linker_listing);
    $("opt_lnk_map").checked = Boolean(o.listing.linker_map);
    $("opt_lnk_callgraph").checked = Boolean(o.listing.linker_callgraph);
    $("opt_lnk_symbols").checked = Boolean(o.listing.linker_symbols);
    $("opt_lnk_xref").checked = Boolean(o.listing.linker_xref);
    $("opt_lnk_size").checked = Boolean(o.listing.linker_size);
    $("opt_lnk_totals").checked = Boolean(o.listing.linker_totals);
    $("opt_lnk_unused").checked = Boolean(o.listing.linker_unused);
    $("opt_lnk_veneers").checked = Boolean(o.listing.linker_veneers);
    const setPhase = (pfx, p) => {
      $(`opt_${pfx}_run1`).checked = Boolean(p.run1);
      $(`opt_${pfx}_prog1`).value = p.prog1 || "";
      $(`opt_${pfx}_dos1`).checked = Boolean(p.dos16_1);
      $(`opt_${pfx}_stop1`).checked = Boolean(p.stop1);
      $(`opt_${pfx}_run2`).checked = Boolean(p.run2);
      $(`opt_${pfx}_prog2`).value = p.prog2 || "";
      $(`opt_${pfx}_dos2`).checked = Boolean(p.dos16_2);
      $(`opt_${pfx}_stop2`).checked = Boolean(p.stop2);
    };
    setPhase("bc", o.user.before_compile);
    setPhase("bm", o.user.before_make);
    setPhase("am", o.user.after_make);
    $("opt_beep_end").checked = Boolean(o.user.beep_at_end);
    $("opt_run_deb").checked = Boolean(o.user.start_debug_after_build);
    $("opt_c_defines").value = o.c_cpp.defines || "";
    $("opt_c_undefines").value = o.c_cpp.undefines || "";
    $("opt_c_optim").value = String(o.c_cpp.optim ?? 0);
    $("opt_c_warnings").value = String(o.c_cpp.warnings ?? 2);
    $("opt_c_otime").checked = Boolean(o.c_cpp.optimize_for_time);
    $("opt_c_one_elf").checked = Boolean(o.c_cpp.one_elf_section_per_func);
    $("opt_c_c99").checked = Boolean(o.c_cpp.c99_mode);
    $("opt_c_gnu").checked = Boolean(o.c_cpp.gnu_extensions);
    $("opt_c_strict").checked = Boolean(o.c_cpp.strict_ansi);
    $("opt_c_enum_int").checked = Boolean(o.c_cpp.enum_is_int);
    $("opt_c_plain_ch").checked = Boolean(o.c_cpp.plain_char_is_signed);
    $("opt_c_split_ls").checked = Boolean(o.c_cpp.split_ldm_stm);
    $("opt_c_ropi").checked = Boolean(o.c_cpp.ropi);
    $("opt_c_rwpi").checked = Boolean(o.c_cpp.rwpi);
    $("opt_c_thumb").checked = Boolean(o.c_cpp.thumb_mode);
    $("opt_c_xo").checked = Boolean(o.c_cpp.execute_only);
    $("opt_c_includes").value = o.c_cpp.include_paths || "";
    $("opt_c_misc").value = o.c_cpp.misc_controls || "";
    $("opt_a_interw").checked = Boolean(o.asm.interwork);
    $("opt_a_thumb").checked = Boolean(o.asm.thumb);
    $("opt_a_ropi").checked = Boolean(o.asm.ropi);
    $("opt_a_rwpi").checked = Boolean(o.asm.rwpi);
    $("opt_a_split_ls").checked = Boolean(o.asm.split_ldm_stm);
    $("opt_a_swstk").checked = Boolean(o.asm.sw_stack_check);
    $("opt_a_nowarn").checked = Boolean(o.asm.no_warnings);
    $("opt_a_xo").checked = Boolean(o.asm.execute_only);
    $("opt_a_clang").checked = Boolean(o.asm.use_clang_asm);
    $("opt_a_defines").value = o.asm.defines || "";
    $("opt_a_undefines").value = o.asm.undefines || "";
    $("opt_a_includes").value = o.asm.include_paths || "";
    $("opt_a_misc").value = o.asm.misc_controls || "";
    $("opt_l_umf").checked = Boolean(o.linker.use_memory_layout_from_target);
    $("opt_l_nostlib").checked = Boolean(o.linker.dont_use_std_startup);
    $("opt_l_repfail").checked = Boolean(o.linker.report_might_fail_as_error);
    $("opt_l_ropi").checked = Boolean(o.linker.ropi);
    $("opt_l_rwpi").checked = Boolean(o.linker.rwpi);
    $("opt_l_ro_base").value = o.linker.ro_base || "";
    $("opt_l_rw_base").value = o.linker.rw_base || "";
    $("opt_l_xo_base").value = o.linker.xo_base || "";
    $("opt_l_scatter").value = o.linker.scatter_file || "";
    $("opt_l_misc").value = o.linker.misc_controls || "";
    $("opt_l_disabled_warn").value = o.linker.disabled_warnings || "";
    $("opt_d_sim").checked = Boolean(o.debug.use_simulator);
    $("opt_d_hw").checked = !o.debug.use_simulator;
    $("opt_d_pmon").value = o.debug.driver_dll || "";
    syncDebuggerPresetSelect(o.debug.driver_dll || "");
    $("opt_d_ldapp").checked = Boolean(o.debug.load_app_at_startup);
    $("opt_d_gomain").checked = Boolean(o.debug.run_to_main);
    $("opt_d_tifile").value = o.debug.target_init_file || "";
    $("opt_d_tdll").value = o.debug.target_dll || "";
    $("opt_d_tdlg").value = o.debug.target_dlg_dll || "";
    fillStudioRunConfigInputs();
    $("opt_u_use_target").checked = Boolean(o.utilities.use_target_driver_for_flash);
    $("opt_u_update_before").checked = Boolean(o.utilities.update_flash_before_debug);
    $("opt_u_use_tdr").checked = Boolean(o.utilities.use_debug_driver);
    $("opt_u_flash2").value = o.utilities.flash_driver_dll || "";
    $("opt_u_sel").value = o.utilities.driver_selection || "";
    $("opt_u_use_ext").checked = Boolean(o.utilities.use_external_tool);
    $("opt_u_flash3").value = o.utilities.external_tool_cmd || "";
    $("opt_u_flash4").value = o.utilities.external_tool_args || "";
    updateControlPreviews();
  }
  function readOptionsForm() {
    const o = structuredClone(state.targetOptions);
    o.device.device = $("opt_device").value.trim();
    o.device.vendor = $("opt_vendor").value.trim();
    o.device.pack_id = $("opt_pack_id").value.trim();
    o.device.pack_url = $("opt_pack_url").value.trim();
    o.device.toolset_name = $("opt_toolset_name").value.trim();
    o.device.compiler_used = $("opt_compiler_used").value.trim();
    o.device.cpu = $("opt_cpu").value.trim();
    o.device.use_ac6 = $("opt_use_ac6").value === "1";
    o.target.xtal_mhz = $("opt_xtal_mhz").value.trim();
    o.target.operating_system = Number($("opt_os").value) || 0;
    o.target.svd_file = $("opt_svd_file").value.trim();
    o.target.use_custom_svd = $("opt_use_custom_svd").checked;
    o.target.cross_module_optim = $("opt_uLtcg").checked;
    o.target.use_microlib = $("opt_useUlib").checked;
    o.target.big_endian = $("opt_big_endian").checked;
    o.target.fpu_mode = Number($("opt_fpu").value) || 0;
    const romRows = Array.from($("optRomTableBody").querySelectorAll("tr"));
    romRows.forEach((tr, i) => {
      const inputs = tr.querySelectorAll("input");
      o.target.rom_areas[i].enabled = inputs[0].checked;
      o.target.rom_areas[i].start = inputs[1].value.trim();
      o.target.rom_areas[i].size = inputs[2].value.trim();
      if (inputs[3]?.checked) o.target.rom_startup_slot = i;
    });
    const ramRows = Array.from($("optRamTableBody").querySelectorAll("tr"));
    ramRows.forEach((tr, i) => {
      const inputs = tr.querySelectorAll("input");
      o.target.ram_areas[i].enabled = inputs[0].checked;
      o.target.ram_areas[i].start = inputs[1].value.trim();
      o.target.ram_areas[i].size = inputs[2].value.trim();
      o.target.ram_areas[i].no_init = Boolean(inputs[3]?.checked);
    });
    o.output.output_dir = $("opt_output_dir").value.trim();
    o.output.output_name = $("opt_output_name").value.trim();
    o.output.hex_format = Number($("opt_hex_format").value) || 1;
    o.output.create_executable = $("opt_create_exe").checked;
    o.output.create_lib = $("opt_create_lib").checked;
    o.output.debug_info = $("opt_debug_info").checked;
    o.output.browse_info = $("opt_browse_info").checked;
    o.output.create_hex = $("opt_create_hex").checked;
    o.output.merge_32k = $("opt_merge_32k").checked;
    o.output.create_batch_file = $("opt_create_batch").checked;
    o.listing.listing_path = $("opt_listing_path").value.trim();
    o.listing.generate_listings = $("opt_gen_listings").checked;
    o.listing.asm_listing = $("opt_asm_listing").checked;
    o.listing.asm_xref = $("opt_asm_xref").checked;
    o.listing.c_listing = $("opt_c_listing").checked;
    o.listing.preproc_listing = $("opt_preproc_listing").checked;
    o.listing.linker_listing = $("opt_lnk_listing").checked;
    o.listing.linker_map = $("opt_lnk_map").checked;
    o.listing.linker_callgraph = $("opt_lnk_callgraph").checked;
    o.listing.linker_symbols = $("opt_lnk_symbols").checked;
    o.listing.linker_xref = $("opt_lnk_xref").checked;
    o.listing.linker_size = $("opt_lnk_size").checked;
    o.listing.linker_totals = $("opt_lnk_totals").checked;
    o.listing.linker_unused = $("opt_lnk_unused").checked;
    o.listing.linker_veneers = $("opt_lnk_veneers").checked;
    const getPhase = (pfx) => ({
      run1: $(`opt_${pfx}_run1`).checked,
      prog1: $(`opt_${pfx}_prog1`).value.trim(),
      dos16_1: $(`opt_${pfx}_dos1`).checked,
      stop1: $(`opt_${pfx}_stop1`).checked,
      run2: $(`opt_${pfx}_run2`).checked,
      prog2: $(`opt_${pfx}_prog2`).value.trim(),
      dos16_2: $(`opt_${pfx}_dos2`).checked,
      stop2: $(`opt_${pfx}_stop2`).checked
    });
    o.user.before_compile = getPhase("bc");
    o.user.before_make = getPhase("bm");
    o.user.after_make = getPhase("am");
    o.user.beep_at_end = $("opt_beep_end").checked;
    o.user.start_debug_after_build = $("opt_run_deb").checked;
    o.c_cpp.defines = $("opt_c_defines").value.trim();
    o.c_cpp.undefines = $("opt_c_undefines").value.trim();
    o.c_cpp.optim = Number($("opt_c_optim").value) || 0;
    o.c_cpp.warnings = Number($("opt_c_warnings").value) || 0;
    o.c_cpp.optimize_for_time = $("opt_c_otime").checked;
    o.c_cpp.one_elf_section_per_func = $("opt_c_one_elf").checked;
    o.c_cpp.c99_mode = $("opt_c_c99").checked;
    o.c_cpp.gnu_extensions = $("opt_c_gnu").checked;
    o.c_cpp.strict_ansi = $("opt_c_strict").checked;
    o.c_cpp.enum_is_int = $("opt_c_enum_int").checked;
    o.c_cpp.plain_char_is_signed = $("opt_c_plain_ch").checked;
    o.c_cpp.split_ldm_stm = $("opt_c_split_ls").checked;
    o.c_cpp.ropi = $("opt_c_ropi").checked;
    o.c_cpp.rwpi = $("opt_c_rwpi").checked;
    o.c_cpp.thumb_mode = $("opt_c_thumb").checked;
    o.c_cpp.execute_only = $("opt_c_xo").checked;
    o.c_cpp.include_paths = $("opt_c_includes").value.trim();
    o.c_cpp.misc_controls = $("opt_c_misc").value.trim();
    o.asm.interwork = $("opt_a_interw").checked;
    o.asm.thumb = $("opt_a_thumb").checked;
    o.asm.ropi = $("opt_a_ropi").checked;
    o.asm.rwpi = $("opt_a_rwpi").checked;
    o.asm.split_ldm_stm = $("opt_a_split_ls").checked;
    o.asm.sw_stack_check = $("opt_a_swstk").checked;
    o.asm.no_warnings = $("opt_a_nowarn").checked;
    o.asm.execute_only = $("opt_a_xo").checked;
    o.asm.use_clang_asm = $("opt_a_clang").checked;
    o.asm.defines = $("opt_a_defines").value.trim();
    o.asm.undefines = $("opt_a_undefines").value.trim();
    o.asm.include_paths = $("opt_a_includes").value.trim();
    o.asm.misc_controls = $("opt_a_misc").value.trim();
    o.linker.use_memory_layout_from_target = $("opt_l_umf").checked;
    o.linker.dont_use_std_startup = $("opt_l_nostlib").checked;
    o.linker.report_might_fail_as_error = $("opt_l_repfail").checked;
    o.linker.ropi = $("opt_l_ropi").checked;
    o.linker.rwpi = $("opt_l_rwpi").checked;
    o.linker.ro_base = $("opt_l_ro_base").value.trim();
    o.linker.rw_base = $("opt_l_rw_base").value.trim();
    o.linker.xo_base = $("opt_l_xo_base").value.trim();
    o.linker.scatter_file = $("opt_l_scatter").value.trim();
    o.linker.misc_controls = $("opt_l_misc").value.trim();
    o.linker.disabled_warnings = $("opt_l_disabled_warn").value.trim();
    o.debug.use_simulator = $("opt_d_sim").checked;
    o.debug.driver_dll = $("opt_d_pmon").value.trim();
    o.debug.load_app_at_startup = $("opt_d_ldapp").checked;
    o.debug.run_to_main = $("opt_d_gomain").checked;
    o.debug.target_init_file = $("opt_d_tifile").value.trim();
    o.debug.target_dll = $("opt_d_tdll").value.trim();
    o.debug.target_dlg_dll = $("opt_d_tdlg").value.trim();
    o.utilities.use_target_driver_for_flash = $("opt_u_use_target").checked;
    o.utilities.update_flash_before_debug = $("opt_u_update_before").checked;
    o.utilities.use_debug_driver = $("opt_u_use_tdr").checked;
    o.utilities.flash_driver_dll = $("opt_u_flash2").value.trim();
    o.utilities.driver_selection = $("opt_u_sel").value.trim();
    o.utilities.use_external_tool = $("opt_u_use_ext").checked;
    o.utilities.external_tool_cmd = $("opt_u_flash3").value.trim();
    o.utilities.external_tool_args = $("opt_u_flash4").value.trim();
    return o;
  }
  async function openTargetOptions(initialTabId = "opt-tab-target") {
    await refreshProbeDropdowns();
    const path = state.project?.project_path;
    if (!path || !path.toLowerCase().endsWith(".uvprojx")) {
      $("target-options-title").textContent = "Options for Target (Debug & Download)";
      $("optProjectPath").textContent = "(\u65E0 .uvprojx)";
      $("optStatusMsg").textContent = "\u5F53\u524D\u672A\u6253\u5F00 Keil \u5DE5\u7A0B\uFF0C\u4EC5\u4FDD\u5B58\u8C03\u8BD5\u4E0E\u4E0B\u8F7D\u914D\u7F6E\u3002";
      fillStudioRunConfigInputs();
      const tab = initialTabId === "opt-tab-target" ? "opt-tab-debug" : initialTabId;
      activateTab(tab);
      $("targetOptionsDialog").showModal();
      return;
    }
    const target = state.activeTarget?.name || $("targetSelect").value || void 0;
    const { json } = await api("/api/project/options/get", {
      method: "POST",
      body: JSON.stringify({ path, target })
    });
    if (!json.ok) {
      logEvent(`Cannot load Target Options: ${json.error?.message || "error"}`, "error");
      openOutputPanel();
      appendOutputLine(`[${tsNow()}] *** Options load failed: ${json.error?.message || "error"} ***`);
      return;
    }
    fillOptionsForm(json.data);
    activateTab(initialTabId);
    $("targetOptionsDialog").showModal();
  }
  async function saveTargetOptions() {
    readStudioRunConfigInputs();
    if (!state.targetOptions) {
      $("targetOptionsDialog").close();
      logEvent("Saved Debug & Download settings.", "ok");
      return;
    }
    const updated = readOptionsForm();
    if (updated.debug?.driver_setup) {
      const ds = updated.debug.driver_setup;
      if (ds.debug) {
        ds.debug.max_clock_khz = state.runConfig.flash_clock_khz;
        ds.debug.reset_after_connect = state.runConfig.reset_on_connect;
      }
      if (ds.flash) {
        ds.flash.erase_mode = state.runConfig.flash_erase_mode;
        ds.flash.verify = state.runConfig.flash_verify;
        ds.flash.reset_and_run = state.runConfig.flash_reset_and_run;
      }
      if (ds.pack && state.runConfig.flash_dbgconf) {
        ds.pack.enable_dbgconf = true;
        ds.pack.dbgconf_path = state.runConfig.flash_dbgconf;
        ds.pack.stop_on_error = state.runConfig.flash_dbgconf_stop;
      }
    }
    $("optStatusMsg").textContent = "\u4FDD\u5B58\u4E2D\u2026";
    markTabSaving(updated.project_path);
    let json;
    try {
      ({ json } = await api("/api/project/options/save", {
        method: "POST",
        body: JSON.stringify({ path: updated.project_path, options: updated })
      }));
    } finally {
      unmarkTabSaving(updated.project_path);
    }
    if (!json.ok) {
      $("optStatusMsg").textContent = `\u4FDD\u5B58\u5931\u8D25: ${json.error?.message || "error"}`;
      return;
    }
    markProjectConfigSaved();
    if (json.data?.project) {
      state.project = json.data.project;
      state.activeTarget = (state.project.targets || []).find((t2) => t2.name === updated.target_name) || state.project.targets?.[0] || null;
      renderProjectTree();
      renderPacks();
    }
    $("targetOptionsDialog").close();
    logEvent(`Saved Options for Target '${updated.target_name}'`, "ok");
    await refreshMemoryUsage();
  }
  function initTargetOptionsEvents() {
    $("optCancelBtn").addEventListener("click", () => $("targetOptionsDialog").close());
    $("optOkBtn").addEventListener("click", saveTargetOptions);
    $("optDefaultsBtn").addEventListener("click", () => {
      if (state.targetOptions) fillOptionsForm(state.targetOptions);
      $("optStatusMsg").textContent = "\u5DF2\u8FD8\u539F\u4E3A\u5F53\u524D\u4FDD\u5B58\u503C\u3002";
    });
    $("opt_d_preset").addEventListener("change", (e) => {
      if (e.target.value !== "__custom__") {
        $("opt_d_pmon").value = e.target.value;
        if (state.targetOptions) state.targetOptions.debug.driver_dll = e.target.value;
      }
    });
    $("opt_d_pmon").addEventListener("input", (e) => syncDebuggerPresetSelect(e.target.value));
    $("openDriverSetupBtn").addEventListener("click", () => openDriverSetup("tds-tab-debug"));
    $("openFlashSetupBtn").addEventListener("click", () => openDriverSetup("tds-tab-flash"));
    $("refreshProbesBtn").addEventListener("click", refreshProbeDropdowns);
    $("opt_c_includes_btn")?.addEventListener("click", () => {
      openFolderSetupDialog({
        inputId: "opt_c_includes",
        subtitle: "Setup Compiler Include Paths:",
        onApply: updateControlPreviews
      });
    });
    $("opt_a_includes_btn")?.addEventListener("click", () => {
      openFolderSetupDialog({
        inputId: "opt_a_includes",
        subtitle: "Setup Assembler Include Paths:",
        onApply: updateControlPreviews
      });
    });
    for (const id of [
      "opt_use_ac6",
      "opt_c_optim",
      "opt_c_otime",
      "opt_c_one_elf",
      "opt_c_c99",
      "opt_c_gnu",
      "opt_c_defines",
      "opt_c_includes",
      "opt_c_misc",
      "opt_a_thumb",
      "opt_a_interw",
      "opt_a_defines",
      "opt_a_misc",
      "opt_l_umf",
      "opt_l_scatter",
      "opt_l_ro_base",
      "opt_l_rw_base",
      "opt_l_repfail",
      "opt_l_disabled_warn",
      "opt_l_misc"
    ]) {
      const node = $(id);
      if (node) {
        node.addEventListener("input", updateControlPreviews);
        node.addEventListener("change", updateControlPreviews);
      }
    }
  }

  // src/scope/scope.ts
  var scopeState = {
    connected: false,
    source: "serial",
    tabOpen: false,
    recording: false,
    recordStartedMs: 0,
    recordTimer: 0,
    generation: 1,
    channels: [],
    droppedChunks: 0,
    syncErrors: 0,
    ws: null,
    axon: null,
    elfPath: "",
    axonFingerprint: null,
    symOffset: 0,
    symHasMore: false,
    symChecked: /* @__PURE__ */ new Map(),
    symItems: []
  };
  function currentElfPath() {
    return scopeState.elfPath || state.elfPath || state.activeTarget?.artifact_candidates?.[0] || "";
  }
  function nextColor(idx) {
    return PALETTE[idx % PALETTE.length];
  }
  function pushSlotsToAxon() {
    if (!scopeState.axon) return;
    const activeNames = scopeState.channels.filter((c) => c.enabled).map((c) => c.name);
    scopeState.axon.setSlots(activeNames, scopeState.generation);
  }
  async function syncChannelsToBackend() {
    const { json } = await api("/api/telemetry/channels", {
      method: "POST",
      body: JSON.stringify({
        channels: scopeState.channels.map((c) => ({
          id: c.id,
          name: c.name,
          qualified_name: c.qualified_name,
          source_file: c.source_file || void 0,
          address: c.address ?? void 0,
          scalar_type: c.scalar_type || void 0,
          type_name: c.type_name || void 0,
          unit: c.unit || "",
          color: c.color,
          enabled: c.enabled,
          status: c.status,
          note: c.note || void 0
        }))
      })
    });
    if (json.ok) {
      if (typeof json.data?.generation === "number") {
        scopeState.generation = json.data.generation;
      }
      pushSlotsToAxon();
    }
  }
  function addResolvedChannel(v) {
    const qName = v.qualified_name || v.name;
    const existing = scopeState.channels.find((c) => c.qualified_name === qName);
    if (existing) {
      existing.enabled = true;
      logEvent(`\u793A\u6CE2\u5668\u5DF2\u5B58\u5728\u901A\u9053 '${qName}'\uFF0C\u5DF2\u9AD8\u4EAE\u5B9A\u4F4D\u3002`, "info");
      renderChannelList();
      pushSlotsToAxon();
      return false;
    }
    scopeState.channels.push({
      id: qName,
      name: v.name,
      qualified_name: qName,
      source_file: v.source_file || null,
      address: v.address ?? null,
      scalar_type: v.scalar_type || null,
      type_name: v.type_name || null,
      unit: v.unit || "",
      color: nextColor(scopeState.channels.length),
      enabled: true,
      status: v.status || (v.address != null ? "bound" : "passive")
    });
    void syncChannelsToBackend();
    renderChannelList();
    return true;
  }
  async function addSelectedVarToScope() {
    const expr = getSelectedExpressionForScope();
    if (!expr) {
      logEvent("\u8BF7\u5148\u5728\u7F16\u8F91\u5668\u4E2D\u9009\u4E2D\u6216\u5B9A\u4F4D\u53D8\u91CF\u540D\u518D\u6DFB\u52A0\u5230\u793A\u6CE2\u5668\u3002", "error");
      return;
    }
    const elf = currentElfPath();
    if (!elf) {
      addResolvedChannel({ name: expr, qualified_name: expr, status: "passive" });
      logEvent(`\u65E0 ELF\uFF1A\u5DF2\u6309\u88AB\u52A8\u901A\u9053\u6DFB\u52A0 '${expr}'`, "info");
      return;
    }
    const activeTab = state.openTabs.find((t2) => t2.path === state.activeTabPath && t2.kind !== "scope");
    const { status, json } = await api("/api/symbols/resolve", {
      method: "POST",
      body: JSON.stringify({
        elf_path: elf,
        query: expr,
        source_file: activeTab?.path || void 0
      })
    });
    if (status === 409 && json.error?.details?.candidates?.length) {
      showDisambigDialog(json.error.details.candidates, activeTab?.path || null);
      return;
    }
    if (!json.ok || !json.data) {
      logEvent(`\u6DFB\u52A0\u5230\u793A\u6CE2\u5668\u5931\u8D25 (${expr}): ${json.error?.message || "\u672A\u627E\u5230"}`, "error");
      return;
    }
    const d = json.data;
    addResolvedChannel({
      name: d.name,
      qualified_name: d.qualified_name,
      source_file: d.compilation_unit || activeTab?.path || null,
      address: d.address ?? null,
      scalar_type: d.scalar_type || null,
      type_name: d.type_name || null,
      status: d.address != null ? "bound" : "missing"
    });
    logEvent(`\u5DF2\u6DFB\u52A0\u5230\u793A\u6CE2\u5668: ${d.qualified_name}`, "ok");
  }
  function addWatchVarToScope(w) {
    const qName = w.path || w.name;
    addResolvedChannel({
      name: w.name,
      qualified_name: qName,
      address: w.address ?? null,
      scalar_type: w.scalar_type || null,
      type_name: w.type_name || null,
      status: w.address != null ? "bound" : "passive"
    });
    logEvent(`\u5DF2\u4ECE Watch \u6DFB\u52A0\u5230\u793A\u6CE2\u5668: ${qName}`, "ok");
  }
  function showDisambigDialog(candidates, sourceFile) {
    const dlg = $("scopeDisambigDialog");
    const list = $("scopeDisambigList");
    if (!dlg || !list) return;
    list.replaceChildren();
    for (const c of candidates) {
      const addr = c.address != null ? `0x${c.address.toString(16).toUpperCase()}` : "none";
      list.appendChild(
        el("button", {
          type: "button",
          class: "btn btn-xs",
          style: "text-align:left;justify-content:flex-start",
          text: `${c.qualified_name}  [${c.scalar_type || c.type_name || "?"} @ ${addr}]`,
          onclick: () => {
            addResolvedChannel({
              name: c.name || c.qualified_name,
              qualified_name: c.qualified_name,
              source_file: c.compilation_unit || sourceFile,
              address: c.address ?? null,
              scalar_type: c.scalar_type || null,
              type_name: c.type_name || null,
              status: c.address != null ? "bound" : "missing"
            });
            dlg.close();
          }
        })
      );
    }
    dlg.showModal();
  }
  async function rebindScopeChannelsForElf(elfPath) {
    if (!elfPath) return;
    scopeState.elfPath = elfPath;
    const info = $("scopeElfInfo");
    if (info) info.textContent = elfPath.split(/[\\/]/).pop() || elfPath;
    if (scopeState.channels.length === 0) return;
    const { json } = await api("/api/telemetry/channels/rebind", {
      method: "POST",
      body: JSON.stringify({ elf_path: elfPath })
    });
    if (!json.ok) return;
    scopeState.axonFingerprint = json.data?.axon_fingerprint ?? null;
    const fpText = scopeState.axonFingerprint != null ? ` \xB7 FP=0x${scopeState.axonFingerprint.toString(16).toUpperCase().padStart(8, "0")}` : "";
    if (info) info.textContent = `${elfPath.split(/[\\/]/).pop() || elfPath}${fpText}`;
    scopeState.channels = json.data?.channels || [];
    renderChannelList();
    pushSlotsToAxon();
  }
  async function loadScopeSymbols(reset = true) {
    const elf = currentElfPath();
    const info = $("scopeElfInfo");
    if (!elf) {
      if (info) info.textContent = "\u672A\u9009\u62E9\u56FA\u4EF6\uFF08\u53EF\u70B9\u53F3\u4E0A\u52A0\u8F7D AXF\uFF09";
      return;
    }
    if (reset) {
      scopeState.symOffset = 0;
      scopeState.symItems = [];
    }
    const filter = $("scopeSymSearch")?.value.trim() || "";
    const { json } = await api("/api/symbols", {
      method: "POST",
      body: JSON.stringify({
        elf_path: elf,
        filter,
        ram_only: true,
        scalar32_only: false,
        offset: scopeState.symOffset,
        limit: 100
      })
    });
    if (!json.ok) {
      if (info) info.textContent = `\u89E3\u6790\u5931\u8D25: ${json.error?.message || "error"}`;
      return;
    }
    const d = json.data;
    scopeState.axonFingerprint = d.artifact?.axon_fingerprint ?? null;
    const fpText = scopeState.axonFingerprint != null ? ` \xB7 FP=0x${scopeState.axonFingerprint.toString(16).toUpperCase().padStart(8, "0")}` : "";
    if (info) {
      info.textContent = `${elf.split(/[\\/]/).pop() || elf} (${d.matched}/${d.total})${fpText}`;
    }
    scopeState.symItems = reset ? d.variables || [] : scopeState.symItems.concat(d.variables || []);
    scopeState.symOffset = scopeState.symItems.length;
    scopeState.symHasMore = Boolean(d.has_more);
    const moreBtn = $("scopeSymLoadMoreBtn");
    if (moreBtn) moreBtn.hidden = !scopeState.symHasMore;
    renderSymTree();
  }
  function renderSymTreeRow(container, item, depth, prefix) {
    const key = item.path || item.qualified_name || item.name;
    const row = el("div", { class: "scope-tree-row", style: `padding-inline-start:${4 + depth * 12}px` });
    const isComposite = Boolean(item.has_children && item.type_id != null && item.address != null);
    const expandedBox = el("div", { hidden: true });
    if (isComposite) {
      const expBtn = el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "\u25B8",
        style: "padding:0 3px",
        onclick: async () => {
          if (!expandedBox.hidden) {
            expandedBox.hidden = true;
            expBtn.textContent = "\u25B8";
            return;
          }
          expandedBox.hidden = false;
          expBtn.textContent = "\u25BE";
          if (expandedBox.childElementCount === 0) {
            const { json } = await api("/api/symbols/members", {
              method: "POST",
              body: JSON.stringify({
                elf_path: currentElfPath(),
                type_id: item.type_id,
                base_address: item.address,
                prefix: key,
                deref: false
              })
            });
            if (json.ok && Array.isArray(json.data?.members)) {
              for (const m of json.data.members) {
                renderSymTreeRow(expandedBox, m, depth + 1, key);
              }
            }
          }
        }
      });
      row.appendChild(expBtn);
    } else {
      const chk = el("input", {
        type: "checkbox",
        onchange: (e) => {
          if (e.target.checked) {
            scopeState.symChecked.set(key, {
              name: item.path || item.name,
              qualified_name: key,
              source_file: item.compilation_unit || null,
              address: item.address ?? null,
              scalar_type: item.scalar_type || null,
              type_name: item.type_name || null
            });
          } else {
            scopeState.symChecked.delete(key);
          }
        }
      });
      chk.checked = scopeState.symChecked.has(key);
      row.appendChild(chk);
    }
    const typeLabel = item.scalar_type || item.type_name || (prefix ? "" : "struct");
    row.appendChild(el("span", { text: item.name, title: key }));
    row.appendChild(el("span", { class: "muted small", style: "margin-inline-start:auto", text: String(typeLabel) }));
    container.appendChild(row);
    if (isComposite) container.appendChild(expandedBox);
  }
  function renderSymTree() {
    const tree = $("scopeSymTree");
    if (!tree) return;
    tree.replaceChildren();
    for (const item of scopeState.symItems) {
      renderSymTreeRow(tree, item, 0, "");
    }
  }
  function renderChannelList() {
    const list = $("scopeChannelList");
    if (!list) return;
    list.replaceChildren();
    scopeState.channels.forEach((ch, idx) => {
      const badgeCls = ch.status === "bound" ? "ok" : ch.status === "missing" ? "err" : ch.status === "type_changed" ? "warn" : "";
      const badgeText = ch.status === "bound" ? "OK" : ch.status === "missing" ? "\u7F3A" : ch.status === "type_changed" ? "\u6539" : "\u88AB";
      const chk = el("input", {
        type: "checkbox",
        onchange: (e) => {
          ch.enabled = e.target.checked;
          void syncChannelsToBackend();
        }
      });
      chk.checked = ch.enabled;
      list.appendChild(
        el("div", { class: "scope-ch-row", title: ch.note || ch.qualified_name }, [
          el("span", { class: "muted mono", text: `${idx}` }),
          el("span", { class: "scope-swatch", style: `background:${ch.color}` }),
          chk,
          el("span", {
            text: ch.name.includes("::") ? ch.name.split("::").pop() : ch.name,
            style: "overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1"
          }),
          el("span", { class: `scope-badge ${badgeCls}`, text: badgeText }),
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "\xD7",
            onclick: () => {
              scopeState.channels.splice(idx, 1);
              void syncChannelsToBackend();
              renderChannelList();
            }
          })
        ])
      );
    });
  }
  async function refreshSerialPorts() {
    const sel = $("scopePortSelect");
    if (!sel) return;
    const { json } = await api("/api/telemetry/ports");
    sel.replaceChildren();
    const ports = json.ok ? json.data?.ports || [] : [];
    if (!ports.length) {
      sel.appendChild(el("option", { value: "", text: "(\u65E0\u53EF\u7528\u4E32\u53E3)" }));
      return;
    }
    for (const p of ports) {
      sel.appendChild(el("option", { value: p.name, text: `${p.name} - ${p.description}` }));
    }
  }
  function openStatusWs() {
    if (scopeState.ws) {
      try {
        scopeState.ws.close();
      } catch {
      }
      scopeState.ws = null;
    }
    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const ws = new WebSocket(`${proto}//${window.location.host}/api/telemetry/ws?token=${encodeURIComponent(STUDIO_TOKEN)}`);
    ws.binaryType = "arraybuffer";
    scopeState.ws = ws;
    ws.onmessage = (ev) => {
      if (ev.data instanceof ArrayBuffer) {
        if (scopeState.tabOpen && scopeState.axon) {
          scopeState.axon._parsePackets(new Uint8Array(ev.data));
        }
        return;
      }
      try {
        const msg = JSON.parse(String(ev.data));
        if (msg.type === "stats") {
          scopeState.droppedChunks = msg.dropped_chunks || 0;
          scopeState.syncErrors = msg.sync_errors || 0;
          updateConnStatus();
        } else if (msg.type === "status" && msg.status) {
          scopeState.connected = Boolean(msg.status.connected);
          scopeState.recording = Boolean(msg.status.recording);
          if (typeof msg.status.generation === "number") scopeState.generation = msg.status.generation;
          updateConnStatus();
        } else if (msg.type === "blackbox_triggered") {
          logEvent(`\u6545\u969C\u9ED1\u5323\u5B50\u5DF2\u89E6\u53D1\u5E76\u4FDD\u5B58: ${msg.path}`, "ok");
        } else if (msg.type === "disconnected") {
          scopeState.connected = false;
          updateConnStatus(msg.reason || "\u5DF2\u65AD\u5F00");
          logEvent(`\u793A\u6CE2\u5668\u6570\u636E\u4E2D\u65AD: ${msg.reason || "disconnected"}`, "error");
        }
      } catch {
      }
    };
  }
  function updateConnStatus(override, isError = false) {
    const st = $("scopeConnStatus");
    const btn = $("scopeConnectBtn");
    if (btn) btn.textContent = scopeState.connected ? "\u65AD\u5F00" : "\u8FDE\u63A5";
    if (st) {
      const label = override || (scopeState.connected ? `\u5DF2\u8FDE\u63A5 (${scopeState.source})` : "\u672A\u8FDE\u63A5");
      st.textContent = isError ? label : `${label} \xB7 \u4E22\u5E27 ${scopeState.droppedChunks} \xB7 \u540C\u6B65\u9519 ${scopeState.syncErrors}`;
      st.style.color = isError ? "var(--err)" : "";
    }
    const recBtn = $("scopeRecordBtn");
    if (recBtn) {
      recBtn.textContent = scopeState.recording ? "\u25A0 \u505C\u6B62\u5F55\u5236" : "\u25CF \u5F55\u5236 CSV";
      recBtn.disabled = !scopeState.connected && !scopeState.recording;
      recBtn.title = scopeState.recording ? "\u505C\u6B62\u5F55\u5236 CSV" : scopeState.connected ? "\u5F00\u59CB\u5F55\u5236 CSV" : "\u8BF7\u5148\u8FDE\u63A5\u6570\u636E\u6E90\u540E\u518D\u5F55\u5236 CSV";
    }
  }
  var scopeChannelsRatio = 0.38;
  function syncScopePaneLayout() {
    const chPane = $("scopeChannelsPane");
    const symPane = $("scopeSymbolsPane");
    const splitter = $("scopePaneSplitter");
    const chBtn = $("scopeChannelsToggle");
    const symBtn = $("scopeSymbolsToggle");
    if (!chPane || !symPane) return;
    const cOpen = chPane.dataset.open !== "false";
    const sOpen = symPane.dataset.open !== "false";
    if (chBtn) {
      chBtn.setAttribute("aria-expanded", String(cOpen));
      const chev = chBtn.querySelector(".git-chevron");
      if (chev) chev.textContent = cOpen ? "\u25BE" : "\u25B8";
    }
    if (symBtn) {
      symBtn.setAttribute("aria-expanded", String(sOpen));
      const chev = symBtn.querySelector(".git-chevron");
      if (chev) chev.textContent = sOpen ? "\u25BE" : "\u25B8";
    }
    if (cOpen && sOpen) {
      if (splitter) splitter.hidden = false;
      chPane.style.flex = `${scopeChannelsRatio} 1 0`;
      symPane.style.flex = `${(1 - scopeChannelsRatio).toFixed(4)} 1 0`;
    } else {
      if (splitter) splitter.hidden = true;
      chPane.style.flex = "";
      symPane.style.flex = "";
    }
  }
  function syncScopeExtensionsUi(ax = scopeState.axon) {
    const ext = ax?.getExtensions?.() || { xy: false, fft: false, math: false, stats: false, trigger: false };
    const menu = $("scopeExtMenu");
    if (menu) {
      menu.querySelectorAll("input[data-scope-ext]").forEach((cb) => {
        const key = cb.dataset.scopeExt;
        if (key && key in ext) cb.checked = Boolean(ext[key]);
      });
    }
    const enabledCount = ["xy", "fft", "math", "stats", "trigger"].filter((k) => Boolean(ext[k])).length;
    const extBtn = $("scopeExtBtn");
    if (extBtn) extBtn.textContent = enabledCount > 0 ? `\u9AD8\u7EA7\u529F\u80FD (${enabledCount}/5) \u25BE` : "\u9AD8\u7EA7\u529F\u80FD \u25BE";
    ax?._syncTrigBadge?.();
  }
  function applyScopeExtensionChange(patch) {
    const ax = ensureAxonInstance();
    if (!ax) return;
    ax.setExtensions?.(patch);
    const page = ax.activePage?.();
    if (page) {
      if (patch.xy === false && page.coordMode === "xy") {
        ax.updatePageSetting?.({ coordMode: "yt" });
      }
      if (patch.fft === false && page.fft?.enabled) {
        ax.updateFft?.({ enabled: false });
      }
      if (patch.stats === false && page.statsEnabled) {
        ax.updatePageSetting?.({ statsEnabled: false });
      }
      if (patch.math === false && page.mathChannels?.length) {
        for (const mc of [...page.mathChannels]) {
          ax.removeMathChannel?.(mc.id);
        }
      }
      if (patch.trigger === false && page.trigger?.enabled) {
        ax.updateTrigger?.({ enabled: false });
      }
    }
    syncScopeExtensionsUi(ax);
  }
  async function toggleDemoTelemetry() {
    if (scopeState.connected && scopeState.source === "demo") {
      await disconnectTelemetry();
      logEvent("\u5DF2\u505C\u6B62\u6F14\u793A\u6CE2\u5F62\u4FE1\u53F7", "ok");
      return;
    }
    if (scopeState.connected) {
      await disconnectTelemetry();
    }
    if (scopeState.channels.length === 0) {
      const names = ["target_rpm", "actual_rpm", "current_a", "duty_pct"];
      scopeState.channels = names.map((name, i) => ({
        id: `demo_${name}`,
        name,
        qualified_name: name,
        address: null,
        scalar_type: "f32",
        type_name: "float",
        unit: "",
        color: nextColor(i),
        enabled: true,
        status: "passive"
      }));
      renderChannelList();
    }
    const channel_count = Math.max(1, scopeState.channels.filter((c) => c.enabled).length);
    try {
      const { json } = await api("/api/telemetry/connect", {
        method: "POST",
        body: JSON.stringify({ source: "demo", mode: "justfloat", channel_count })
      });
      if (!json.ok) {
        const errMsg = json.error?.message || "\u672A\u77E5\u9519\u8BEF";
        updateConnStatus(`\u6F14\u793A\u6CE2\u5F62\u542F\u52A8\u5931\u8D25: ${errMsg}`, true);
        logEvent(`\u6F14\u793A\u6CE2\u5F62\u542F\u52A8\u5931\u8D25: ${errMsg}`, "error");
        return;
      }
      scopeState.connected = true;
      scopeState.source = "demo";
      if (typeof json.data?.generation === "number") scopeState.generation = json.data.generation;
      updateConnStatus("\u5DF2\u8FDE\u63A5 (demo)");
      openScopeTab();
      const ax = ensureAxonInstance();
      if (ax) {
        clearAxonBuffers();
        pushSlotsToAxon();
        ax.updatePageSetting?.({ dynamicY: true });
      }
      openStatusWs();
      logEvent("\u5DF2\u5F00\u542F\u6F14\u793A\u6CE2\u5F62\u4FE1\u53F7 (Demo)", "ok");
    } catch (err) {
      const errMsg = String(err);
      updateConnStatus(`\u6F14\u793A\u6CE2\u5F62\u5F02\u5E38: ${errMsg}`, true);
      logEvent(`\u6F14\u793A\u6CE2\u5F62\u5F02\u5E38: ${errMsg}`, "error");
    }
  }
  function ensureAxonInstance() {
    if (scopeState.axon) return scopeState.axon;
    if (typeof window.AxonScopeManager !== "function") {
      logEvent("AxonScopeManager \u672A\u52A0\u8F7D\u3002", "error");
      return null;
    }
    scopeState.axon = new window.AxonScopeManager({
      host: $("scope-plot"),
      tabsHost: $("scope-page-tabs"),
      sidebarEl: $("scope-value-sidebar"),
      sidebarListEl: $("scope-value-list"),
      sidebarToggleBtn: $("scopeSidebarToggleBtn"),
      recToggleBtn: null,
      trigBadgeBtn: $("scopeTrigBadgeBtn"),
      emptyEl: $("scope-empty"),
      menuEl: $("scope-context-menu"),
      token: STUDIO_TOKEN,
      isStandalone: false,
      onAction: (action, payload) => {
        if (action === "toggle-demo") {
          $("scope-context-menu")?.classList.add("hidden");
          void toggleDemoTelemetry();
        } else if (action === "toast" && payload) {
          logEvent(String(payload), "ok");
        } else if (action === "export-scope-csv" && typeof payload?.fallback === "function") {
          payload.fallback();
        }
      }
    });
    scopeState.axon.renderPageTabs?.();
    syncScopeExtensionsUi(scopeState.axon);
    return scopeState.axon;
  }
  async function disconnectTelemetry() {
    if (scopeState.recording) {
      await api("/api/telemetry/record/stop", { method: "POST", body: "{}" });
      scopeState.recording = false;
      if (scopeState.recordTimer) {
        window.clearInterval(scopeState.recordTimer);
        scopeState.recordTimer = 0;
      }
      const ri = $("scopeRecordInfo");
      if (ri) ri.textContent = "";
    }
    if (scopeState.connected) {
      await api("/api/telemetry/disconnect", { method: "POST", body: "{}" });
      scopeState.connected = false;
    }
    if (scopeState.ws) {
      try {
        scopeState.ws.close();
      } catch {
      }
      scopeState.ws = null;
    }
    updateConnStatus();
  }
  function clearAxonBuffers() {
    const ax = scopeState.axon;
    if (!ax) return;
    if (ax.buffers && typeof ax.buffers.entries === "function") {
      for (const [pageId, b] of ax.buffers.entries()) {
        try {
          const page = Array.isArray(ax.pages) ? ax.pages.find((p) => p.id === pageId) : null;
          const paths = typeof ax.allChannelPaths === "function" && page ? ax.allChannelPaths(page) : ax.slots || [];
          b?.clear?.();
          b?.ensureChannels?.(paths);
        } catch {
        }
      }
    }
    try {
      ax.latestValues?.clear?.();
    } catch {
    }
    try {
      ax.triggerRuntime?.clear?.();
    } catch {
    }
    try {
      ax._mathRuntime?.clear?.();
    } catch {
    }
    ax.viewX = null;
    try {
      ax.laneY?.clear?.();
    } catch {
    }
    ax.dirty = true;
  }
  function releaseAxonPlots() {
    const ax = scopeState.axon;
    if (!ax) return;
    ax.renderEnabled = false;
    ax.stageFocused = false;
    try {
      ax.stopStream?.();
    } catch {
    }
    if (ax.rafId) {
      window.cancelAnimationFrame(ax.rafId);
      ax.rafId = 0;
    }
    if (Array.isArray(ax.plots)) {
      for (const u of ax.plots) {
        try {
          u?.destroy?.();
        } catch {
        }
      }
      ax.plots = [];
    }
    ax.laneEls = [];
    if (ax.fftPlot) {
      try {
        ax.fftPlot.destroy();
      } catch {
      }
      ax.fftPlot = null;
    }
    clearAxonBuffers();
    const plotHost = document.getElementById("scope-plot");
    if (plotHost) plotHost.replaceChildren();
    const valueList = document.getElementById("scope-value-list");
    if (valueList) valueList.replaceChildren();
  }
  function initScope() {
    const chPane = $("scopeChannelsPane");
    const symPane = $("scopeSymbolsPane");
    $("scopeChannelsToggle")?.addEventListener("click", () => {
      if (!chPane) return;
      chPane.dataset.open = chPane.dataset.open === "false" ? "true" : "false";
      syncScopePaneLayout();
    });
    $("scopeSymbolsToggle")?.addEventListener("click", () => {
      if (!symPane) return;
      symPane.dataset.open = symPane.dataset.open === "false" ? "true" : "false";
      syncScopePaneLayout();
    });
    const scopeSplitter = $("scopePaneSplitter");
    const scopePanesHost = $("scopeSidebarPanes");
    if (scopeSplitter && scopePanesHost) {
      let dragging = false;
      scopeSplitter.addEventListener("pointerdown", (e) => {
        dragging = true;
        scopeSplitter.classList.add("dragging");
        scopeSplitter.setPointerCapture?.(e.pointerId);
        e.preventDefault();
      });
      scopeSplitter.addEventListener("pointermove", (e) => {
        if (!dragging) return;
        const rect = scopePanesHost.getBoundingClientRect();
        if (rect.height < 120) return;
        const raw = (e.clientY - rect.top) / rect.height;
        scopeChannelsRatio = Math.max(0.18, Math.min(0.82, raw));
        syncScopePaneLayout();
      });
      const endDrag = () => {
        if (!dragging) return;
        dragging = false;
        scopeSplitter.classList.remove("dragging");
      };
      scopeSplitter.addEventListener("pointerup", endDrag);
      scopeSplitter.addEventListener("pointercancel", endDrag);
    }
    syncScopePaneLayout();
    updateConnStatus();
    const extBtn = $("scopeExtBtn");
    const extMenu = $("scopeExtMenu");
    extBtn?.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!extMenu) return;
      const willOpen = extMenu.hidden;
      extMenu.hidden = !willOpen;
      if (willOpen) syncScopeExtensionsUi();
    });
    extMenu?.addEventListener("click", (e) => e.stopPropagation());
    extMenu?.querySelectorAll("input[data-scope-ext]")?.forEach((cb) => {
      cb.addEventListener("change", () => {
        const key = cb.dataset.scopeExt;
        if (key) applyScopeExtensionChange({ [key]: cb.checked });
      });
    });
    $("scopeExtAllOnBtn")?.addEventListener("click", () => {
      applyScopeExtensionChange({ xy: true, fft: true, math: true, stats: true, trigger: true });
    });
    $("scopeExtAllOffBtn")?.addEventListener("click", () => {
      applyScopeExtensionChange({ xy: false, fft: false, math: false, stats: false, trigger: false });
    });
    document.addEventListener("click", () => {
      if (extMenu && !extMenu.hidden) extMenu.hidden = true;
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && extMenu && !extMenu.hidden) extMenu.hidden = true;
    });
    window.__mcuOnAddToScope = () => {
      void addSelectedVarToScope();
    };
    window.__mcuOnScopeTabShown = () => {
      scopeState.tabOpen = true;
      const ax = ensureAxonInstance();
      if (!ax) return;
      syncScopeExtensionsUi(ax);
      pushSlotsToAxon();
      ax._renderRightSidebar?.();
      ax.renderEnabled = true;
      ax.stageFocused = true;
      ax.dirty = true;
      if (!ax.plots?.length) ax._rebuildPlots?.();
      ax._resizePlotsToHost?.();
      if (!ax.rafId && typeof ax._tick === "function") {
        ax.rafId = window.requestAnimationFrame(ax._tick);
      }
    };
    window.__mcuOnScopeTabHidden = () => {
      if (!scopeState.axon) return;
      scopeState.axon.renderEnabled = false;
      scopeState.axon.stageFocused = false;
    };
    window.__mcuOnScopeTabClosed = () => {
      scopeState.tabOpen = false;
      releaseAxonPlots();
      void disconnectTelemetry();
    };
    window.__mcuOnScopeThemeChange = () => {
      scopeState.axon?.refreshTheme?.();
    };
    $("scopeOpenWorkbenchBtn")?.addEventListener("click", () => {
      openScopeTab();
      ensureAxonInstance();
      void loadScopeSymbols(true);
    });
    const udpBindInput = $("scopeUdpBind");
    const udpRemoteInput = $("scopeUdpRemote");
    try {
      const savedBind = localStorage.getItem("mcu-scope-udp-bind");
      const savedRemote = localStorage.getItem("mcu-scope-udp-remote");
      if (udpBindInput && savedBind) udpBindInput.value = savedBind;
      if (udpRemoteInput && savedRemote) udpRemoteInput.value = savedRemote;
    } catch {
    }
    const saveUdpPrefs = () => {
      try {
        if (udpBindInput) localStorage.setItem("mcu-scope-udp-bind", udpBindInput.value.trim());
        if (udpRemoteInput) localStorage.setItem("mcu-scope-udp-remote", udpRemoteInput.value.trim());
      } catch {
      }
      scheduleSaveWorkspaceMemory();
    };
    udpBindInput?.addEventListener("input", saveUdpPrefs);
    udpBindInput?.addEventListener("change", saveUdpPrefs);
    udpRemoteInput?.addEventListener("input", saveUdpPrefs);
    udpRemoteInput?.addEventListener("change", saveUdpPrefs);
    $("scopeSourceSelect")?.addEventListener("change", (e) => {
      const val = e.target.value;
      const isUdp = val === "udp";
      const serialRow = $("scopeSerialRow");
      const udpRow = $("scopeUdpRow");
      if (serialRow) serialRow.hidden = isUdp;
      if (udpRow) udpRow.hidden = !isUdp;
      if (scopeState.connected) {
        void disconnectTelemetry();
      }
      if (!isUdp) void refreshSerialPorts();
    });
    void refreshSerialPorts();
    $("scopeRefreshPortsBtn")?.addEventListener("click", () => void refreshSerialPorts());
    $("scopeConnectBtn")?.addEventListener("click", async () => {
      if (scopeState.connected) {
        await disconnectTelemetry();
        return;
      }
      const connectBtn = $("scopeConnectBtn");
      const sel = $("scopeSourceSelect").value;
      const isUdp = sel === "udp";
      const source = isUdp ? "udp" : "serial";
      const mode = "axon_active";
      const port = !isUdp ? $("scopePortSelect").value || void 0 : void 0;
      const baud = Number($("scopeBaudSelect").value) || 921600;
      const udp_bind = isUdp ? $("scopeUdpBind")?.value.trim() || "0.0.0.0:0" : void 0;
      const udp_remote = isUdp ? $("scopeUdpRemote")?.value.trim() || void 0 : void 0;
      const channel_count = Math.max(1, scopeState.channels.filter((c) => c.enabled).length);
      scopeState.source = source;
      if (connectBtn) {
        connectBtn.disabled = true;
        connectBtn.textContent = "\u8FDE\u63A5\u4E2D\u2026";
      }
      updateConnStatus("\u6B63\u5728\u8FDE\u63A5\u2026");
      try {
        const { json } = await api("/api/telemetry/connect", {
          method: "POST",
          body: JSON.stringify({ source, port, baud, mode, channel_count, udp_bind, udp_remote })
        });
        if (!json.ok) {
          const errMsg = json.error?.message || "\u672A\u77E5\u9519\u8BEF";
          updateConnStatus(`\u8FDE\u63A5\u5931\u8D25: ${errMsg}`, true);
          logEvent(`\u793A\u6CE2\u5668\u8FDE\u63A5\u5931\u8D25: ${errMsg}`, "error");
          return;
        }
        scopeState.connected = true;
        if (typeof json.data?.generation === "number") scopeState.generation = json.data.generation;
        const realBind = json.data?.udp_bind || udp_bind;
        const detail = isUdp ? ` ${realBind}${udp_remote ? ` -> ${udp_remote}` : ""}` : port ? ` ${port}` : "";
        updateConnStatus(`\u5DF2\u8FDE\u63A5 (${source}${detail})`);
        openScopeTab();
        const ax = ensureAxonInstance();
        if (ax) {
          clearAxonBuffers();
          pushSlotsToAxon();
        }
        openStatusWs();
        if (isUdp) scheduleSaveWorkspaceMemory();
        logEvent(`\u793A\u6CE2\u5668\u5DF2\u8FDE\u63A5 (${source}${detail})`, "ok");
        if (scopeState.channels.some((c) => c.enabled && c.address != null)) {
          await syncChannelsToBackend();
          const { json: pushJson } = await api("/api/telemetry/config/push", {
            method: "POST",
            body: JSON.stringify({
              elf_path: currentElfPath() || void 0,
              fingerprint: scopeState.axonFingerprint ?? void 0
            })
          });
          if (pushJson.ok) {
            if (typeof pushJson.data?.generation === "number") {
              scopeState.generation = pushJson.data.generation;
              pushSlotsToAxon();
            }
            const fpHex = `0x${(pushJson.data?.fingerprint ?? 0).toString(16).toUpperCase().padStart(8, "0")}`;
            updateConnStatus(`\u5DF2\u4E0B\u53D1 ${pushJson.data.channel_count} \u901A\u9053 \xB7 FP=${fpHex}`);
            logEvent(`\u5DF2\u81EA\u52A8\u4E0B\u53D1 Axon \u914D\u7F6E\u5E27 (${pushJson.data.bytes_sent}B, FP=${fpHex})`, "ok");
          } else {
            const msg = pushJson.error?.message || "error";
            updateConnStatus(`\u914D\u7F6E\u4E0B\u53D1\u5931\u8D25: ${msg}`, true);
            logEvent(`\u8FDE\u63A5\u5DF2\u5EFA\u7ACB\uFF0C\u4F46\u81EA\u52A8\u4E0B\u53D1\u914D\u7F6E\u5931\u8D25: ${msg}`, "error");
          }
        }
      } catch (err) {
        const errMsg = String(err);
        updateConnStatus(`\u8FDE\u63A5\u5F02\u5E38: ${errMsg}`, true);
        logEvent(`\u793A\u6CE2\u5668\u8FDE\u63A5\u5F02\u5E38: ${errMsg}`, "error");
      } finally {
        if (connectBtn) {
          connectBtn.disabled = false;
          connectBtn.textContent = scopeState.connected ? "\u65AD\u5F00" : "\u8FDE\u63A5";
        }
      }
    });
    $("scopePushConfigBtn")?.addEventListener("click", async () => {
      await syncChannelsToBackend();
      const { json } = await api("/api/telemetry/config/push", {
        method: "POST",
        body: JSON.stringify({
          elf_path: currentElfPath() || void 0,
          fingerprint: scopeState.axonFingerprint ?? void 0
        })
      });
      if (json.ok) {
        if (typeof json.data?.generation === "number") {
          scopeState.generation = json.data.generation;
          pushSlotsToAxon();
        }
        const fpHex = `0x${(json.data?.fingerprint ?? 0).toString(16).toUpperCase().padStart(8, "0")}`;
        updateConnStatus(`\u5DF2\u4E0B\u53D1 ${json.data.channel_count} \u901A\u9053 \xB7 FP=${fpHex} (${json.data.bytes_sent}B)`);
        logEvent(`\u5DF2\u4E0B\u53D1 Axon \u914D\u7F6E\u5E27 (${json.data.bytes_sent}B, FP=${fpHex})`, "ok");
      } else {
        const msg = json.error?.message || "error";
        updateConnStatus(`\u4E0B\u53D1\u5931\u8D25: ${msg}`, true);
        logEvent(`\u4E0B\u53D1 Axon \u914D\u7F6E\u5931\u8D25: ${msg}`, "error");
      }
    });
    $("scopeClearChBtn")?.addEventListener("click", () => {
      scopeState.channels = [];
      void syncChannelsToBackend();
      renderChannelList();
    });
    $("scopeLoadElfBtn")?.addEventListener("click", async () => {
      const { json } = await api("/api/dialog/open", {
        method: "POST",
        body: JSON.stringify({ kind: "elf", initial_dir: state.project?.base_dir || void 0 })
      });
      if (json.ok && !json.data?.cancelled && json.data?.path) {
        scopeState.elfPath = json.data.path;
        await loadScopeSymbols(true);
        await rebindScopeChannelsForElf(json.data.path);
      }
    });
    $("scopeSymSearchBtn")?.addEventListener("click", () => void loadScopeSymbols(true));
    $("scopeSymSearch")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") void loadScopeSymbols(true);
    });
    $("scopeSymLoadMoreBtn")?.addEventListener("click", () => void loadScopeSymbols(false));
    $("scopeAddCheckedBtn")?.addEventListener("click", () => {
      let added = 0;
      for (const v of scopeState.symChecked.values()) {
        if (addResolvedChannel(v)) added++;
      }
      scopeState.symChecked.clear();
      renderSymTree();
      logEvent(`\u5DF2\u6279\u91CF\u6DFB\u52A0 ${added} \u4E2A\u53D8\u91CF\u5230\u793A\u6CE2\u5668`, "ok");
    });
    $("scopePauseBtn")?.addEventListener("click", () => {
      scopeState.axon?.toggleFreeze?.();
    });
    $("scopeAutoYBtn")?.addEventListener("click", () => {
      scopeState.axon?.autoFitYOnce?.();
    });
    $("scopeResetViewBtn")?.addEventListener("click", () => {
      scopeState.axon?.resetActiveView?.();
    });
    $("scopeTrigBadgeBtn")?.addEventListener("click", () => {
      scopeState.axon?.armTrigger?.();
    });
    $("scopeRecordBtn")?.addEventListener("click", async () => {
      if (!scopeState.recording) {
        if (!scopeState.connected) return;
        const { json } = await api("/api/telemetry/record/start", { method: "POST", body: "{}" });
        if (json.ok) {
          scopeState.recording = true;
          scopeState.recordStartedMs = Date.now();
          if (scopeState.recordTimer) window.clearInterval(scopeState.recordTimer);
          scopeState.recordTimer = window.setInterval(() => {
            const ri = $("scopeRecordInfo");
            if (ri) ri.textContent = `REC ${((Date.now() - scopeState.recordStartedMs) / 1e3).toFixed(1)}s`;
          }, 200);
          updateConnStatus();
          logEvent(`\u5F00\u59CB\u5F55\u5236 CSV: ${json.data.path}`, "ok");
        } else {
          logEvent(`\u5F55\u5236 CSV \u5931\u8D25: ${json.error?.message || "\u672A\u77E5\u9519\u8BEF"}`, "error");
        }
      } else {
        const { json } = await api("/api/telemetry/record/stop", { method: "POST", body: "{}" });
        scopeState.recording = false;
        if (scopeState.recordTimer) {
          window.clearInterval(scopeState.recordTimer);
          scopeState.recordTimer = 0;
        }
        $("scopeRecordInfo").textContent = "";
        updateConnStatus();
        if (json.ok && json.data?.path) {
          logEvent(`\u5F55\u5236\u5B8C\u6210: ${json.data.path} (${json.data.samples} \u5E27)`, "ok");
        }
      }
    });
    $("scopeBlackboxArmBtn")?.addEventListener("click", async () => {
      const { json } = await api("/api/telemetry/blackbox/arm", {
        method: "POST",
        body: JSON.stringify({ channel_index: 0, slope: "rising", threshold: 500 })
      });
      if (json.ok) logEvent("\u6545\u969C\u9ED1\u5323\u5B50\u5DF2\u5E03\u9632", "ok");
    });
    $("scopeBlackboxDumpBtn")?.addEventListener("click", async () => {
      const { json } = await api("/api/telemetry/blackbox/dump", { method: "POST", body: "{}" });
      if (json.ok) logEvent(`\u9ED1\u5323\u5B50\u5DF2\u5BFC\u51FA: ${json.data.path}`, "ok");
    });
    let sdkInstallDir = "";
    let sdkRamRegions = [];
    let sdkPreviewFiles = {};
    let sdkActiveFile = "examples/axon_example_freertos.c";
    let sdkPreviewTimer = 0;
    const fmtHex32 = (n) => `0x${(n >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
    const parseHexOrDec = (raw) => {
      const s = raw.trim();
      if (!s) return null;
      const v = /^0x/i.test(s) ? parseInt(s, 16) : parseInt(s, 10);
      return Number.isFinite(v) && v >= 0 && v <= 4294967295 ? v : null;
    };
    const collectSdkOptions = () => ({
      port: $("scopeSdkPort")?.value || "bare_metal",
      header: ($("scopeSdkHeader")?.value || "AA55").trim(),
      max_channels: Number($("scopeSdkMaxCh")?.value) || 12,
      frame_timeout_ms: Number($("scopeSdkTimeout")?.value) || 500,
      rx_ring_size: Number($("scopeSdkRing")?.value) || 256,
      ram_regions: sdkRamRegions,
      include_justfloat: Boolean($("scopeSdkJustFloat")?.checked),
      enable_cmd_reset: Boolean($("scopeSdkCmdReset")?.checked),
      allow_zero_fingerprint: Boolean($("scopeSdkZeroFp")?.checked),
      strict_alignment: Boolean($("scopeSdkStrictAlign")?.checked)
    });
    const renderSdkPreview = () => {
      const pre = $("scopeSdkPreviewCode");
      if (pre) pre.textContent = sdkPreviewFiles[sdkActiveFile] || "// \u6682\u65E0\u9884\u89C8\u5185\u5BB9";
      document.querySelectorAll(".sdk-tab-btn").forEach((btn) => {
        const f = btn.dataset.sdkFile || "";
        btn.classList.toggle("is-active", f === sdkActiveFile);
      });
    };
    const refreshSdkPreview = async () => {
      const st = $("scopeSdkStatus");
      const { json } = await api("/api/telemetry/sdk/preview", {
        method: "POST",
        body: JSON.stringify({ options: collectSdkOptions() })
      });
      if (json.ok && json.data?.files) {
        sdkPreviewFiles = json.data.files;
        renderSdkPreview();
        if (st && st.dataset.err === "1") {
          st.textContent = "\u4EC5\u5199\u5165 Middlewares/AxonTelemetry/\uFF0C\u4E0D\u4FEE\u6539 main.c \u6216\u4E2D\u65AD\u6587\u4EF6\u3002";
          st.style.color = "";
          st.dataset.err = "0";
        }
      } else if (st) {
        st.textContent = `\u53C2\u6570\u9519\u8BEF: ${json.error?.message || "\u65E0\u6548\u53C2\u6570"}`;
        st.style.color = "var(--err)";
        st.dataset.err = "1";
      }
    };
    const scheduleSdkPreview = () => {
      if (sdkPreviewTimer) window.clearTimeout(sdkPreviewTimer);
      sdkPreviewTimer = window.setTimeout(() => void refreshSdkPreview(), 180);
    };
    const renderSdkRamRows = () => {
      const host = $("scopeSdkRamList");
      if (!host) return;
      host.replaceChildren();
      sdkRamRegions.forEach((reg, idx) => {
        const nameInput = el("input", { type: "text", value: reg.name, title: "\u533A\u57DF\u540D" });
        const startInput = el("input", { type: "text", value: fmtHex32(reg.start), title: "\u8D77\u59CB\u5730\u5740 (\u5305\u542B)" });
        const endInput = el("input", { type: "text", value: fmtHex32(reg.end), title: "\u7ED3\u675F\u5730\u5740 (\u4E0D\u5305\u542B)" });
        nameInput.addEventListener("input", () => {
          reg.name = nameInput.value;
          scheduleSdkPreview();
        });
        startInput.addEventListener("change", () => {
          const v = parseHexOrDec(startInput.value);
          if (v !== null) {
            reg.start = v;
            scheduleSdkPreview();
          }
        });
        endInput.addEventListener("change", () => {
          const v = parseHexOrDec(endInput.value);
          if (v !== null) {
            reg.end = v;
            scheduleSdkPreview();
          }
        });
        const delBtn = el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\xD7",
          title: "\u5220\u9664\u533A\u57DF",
          onclick: () => {
            if (sdkRamRegions.length <= 1) return;
            sdkRamRegions.splice(idx, 1);
            renderSdkRamRows();
            scheduleSdkPreview();
          }
        });
        host.appendChild(el("div", { class: "sdk-ram-row" }, [nameInput, startInput, endInput, delBtn]));
      });
    };
    $("scopeSdkBtn")?.addEventListener("click", async () => {
      const dlg = $("scopeSdkDialog");
      if (!dlg) return;
      if (!dlg.open) dlg.showModal();
      const info = $("scopeSdkDetectInfo");
      const st = $("scopeSdkStatus");
      if (info) info.textContent = "\u6B63\u5728\u63A2\u6D4B\u5F53\u524D\u5DE5\u7A0B\u4E0E\u677F\u7EA7\u4FE1\u606F\u2026";
      if (st) {
        st.textContent = "\u4EC5\u5199\u5165 Middlewares/AxonTelemetry/\uFF0C\u4E0D\u4FEE\u6539 main.c \u6216\u4E2D\u65AD\u6587\u4EF6\u3002";
        st.style.color = "";
        st.dataset.err = "0";
      }
      const { json } = await api("/api/telemetry/sdk/detect", {
        method: "POST",
        body: JSON.stringify({
          project_path: state.project?.project_path || void 0,
          target_name: state.activeTarget?.name || void 0,
          elf_path: currentElfPath() || void 0
        })
      });
      if (!json.ok) {
        if (info) info.textContent = `\u63A2\u6D4B\u5931\u8D25: ${json.error?.message || "\u672A\u77E5\u9519\u8BEF"}`;
        return;
      }
      const d = json.data;
      sdkInstallDir = d.install_dir || "";
      const opts = d.options;
      $("scopeSdkPort").value = opts.port || "bare_metal";
      $("scopeSdkHeader").value = opts.header || "AA55";
      $("scopeSdkMaxCh").value = String(opts.max_channels ?? 12);
      $("scopeSdkTimeout").value = String(opts.frame_timeout_ms ?? 500);
      $("scopeSdkRing").value = String(opts.rx_ring_size ?? 256);
      $("scopeSdkJustFloat").checked = Boolean(opts.include_justfloat);
      $("scopeSdkCmdReset").checked = Boolean(opts.enable_cmd_reset);
      $("scopeSdkZeroFp").checked = Boolean(opts.allow_zero_fingerprint);
      $("scopeSdkStrictAlign").checked = Boolean(opts.strict_alignment);
      sdkRamRegions = Array.isArray(opts.ram_regions) ? opts.ram_regions : [];
      renderSdkRamRows();
      sdkActiveFile = opts.port === "freertos" ? "examples/axon_example_freertos.c" : "examples/axon_example_baremetal.c";
      if (info) {
        const chip = d.device ? `\u82AF\u7247: ${d.device}` : "\u672A\u7ED1\u5B9A\u82AF\u7247";
        const installed = d.already_installed ? " \xB7 \u5DF2\u5B89\u88C5(\u53EF\u8986\u76D6\u5347\u7EA7)" : "";
        info.textContent = `${chip} \xB7 ${d.detection_reason}${installed}${sdkInstallDir ? ` \xB7 \u76EE\u6807: ${sdkInstallDir}` : ""}`;
      }
      await refreshSdkPreview();
    });
    [
      "scopeSdkPort",
      "scopeSdkHeader",
      "scopeSdkMaxCh",
      "scopeSdkTimeout",
      "scopeSdkRing",
      "scopeSdkJustFloat",
      "scopeSdkCmdReset",
      "scopeSdkZeroFp",
      "scopeSdkStrictAlign"
    ].forEach((id) => {
      $(id)?.addEventListener("change", scheduleSdkPreview);
      $(id)?.addEventListener("input", scheduleSdkPreview);
    });
    $("scopeSdkAddRamBtn")?.addEventListener("click", () => {
      sdkRamRegions.push({ name: `RAM_${sdkRamRegions.length}`, start: 603979776, end: 604504064 });
      renderSdkRamRows();
      scheduleSdkPreview();
    });
    document.querySelectorAll(".sdk-tab-btn").forEach((btn) => {
      btn.addEventListener("click", () => {
        sdkActiveFile = btn.dataset.sdkFile || "axon_config.h";
        renderSdkPreview();
      });
    });
    $("scopeSdkCopyBtn")?.addEventListener("click", async () => {
      const txt = sdkPreviewFiles[sdkActiveFile] || "";
      if (!txt) return;
      try {
        await navigator.clipboard.writeText(txt);
        const st = $("scopeSdkStatus");
        if (st) {
          st.textContent = `\u5DF2\u590D\u5236 ${sdkActiveFile}`;
          st.style.color = "var(--ok)";
        }
      } catch {
        logEvent("\u526A\u8D34\u677F\u4E0D\u53EF\u7528\uFF0C\u8BF7\u624B\u52A8\u9009\u4E2D\u590D\u5236\u3002", "error");
      }
    });
    const closeSdkDlg = () => $("scopeSdkDialog")?.close();
    $("scopeSdkCloseBtn")?.addEventListener("click", closeSdkDlg);
    $("scopeSdkCloseTopBtn")?.addEventListener("click", closeSdkDlg);
    $("scopeSdkInstallBtn")?.addEventListener("click", async () => {
      const projPath = state.project?.project_path || "";
      const st = $("scopeSdkStatus");
      const btn = $("scopeSdkInstallBtn");
      if (btn) btn.disabled = true;
      if (projPath) markTabSaving(projPath);
      try {
        const { json } = await api("/api/telemetry/sdk/install", {
          method: "POST",
          body: JSON.stringify({
            project_path: projPath || void 0,
            target_name: state.activeTarget?.name || void 0,
            install_dir: sdkInstallDir || void 0,
            options: collectSdkOptions(),
            register_in_project: true
          })
        });
        if (!json.ok) {
          const msg2 = json.error?.message || "\u5B89\u88C5\u5931\u8D25";
          if (st) {
            st.textContent = msg2;
            st.style.color = "var(--err)";
            st.dataset.err = "1";
          }
          logEvent(`Axon SDK \u6DFB\u52A0\u5931\u8D25: ${msg2}`, "error");
          return;
        }
        markProjectConfigSaved();
        const d = json.data;
        const msg = `\u5DF2\u5199\u5165 ${d.files_written?.length || 0} \u4E2A\u6587\u4EF6\u5230 ${d.install_dir}` + (d.uvprojx_updated ? " \xB7 \u5DF2\u6CE8\u518C .uvprojx (AxonTelemetry \u7EC4 + AlwaysBuild + IncludePath)" : "");
        if (st) {
          st.textContent = msg;
          st.style.color = "var(--ok)";
          st.dataset.err = "0";
        }
        logEvent(msg, "ok");
        if (projPath && d.uvprojx_updated) {
          await inspectProject(projPath, state.activeTarget?.name);
        }
      } finally {
        if (projPath) unmarkTabSaving(projPath);
        if (btn) btn.disabled = false;
      }
    });
    window.addEventListener("keydown", (e) => {
      if (!scopeState.tabOpen || state.activeTabPath !== SCOPE_TAB_PATH) return;
      const wb = document.getElementById("scopeWorkbench");
      if (!wb || wb.hidden) return;
      if (document.querySelector("dialog[open]")) return;
      if (e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
      const tgt = e.target;
      if (tgt && (tgt.tagName === "INPUT" || tgt.tagName === "TEXTAREA" || tgt.tagName === "SELECT" || tgt.isContentEditable)) {
        return;
      }
      const ax = scopeState.axon;
      if (e.key === "/") {
        e.preventDefault();
        const sideBtn = document.querySelector('[data-side="side-scope"]');
        const sideView = document.getElementById("side-scope");
        if (sideView?.hidden || document.body.classList.contains("sidebar-hidden")) {
          sideBtn?.click();
        }
        if (symPane && symPane.dataset.open === "false") {
          symPane.dataset.open = "true";
          syncScopePaneLayout();
        }
        const search = document.getElementById("scopeSymSearch");
        search?.focus();
        search?.select();
        return;
      }
      if (!ax) return;
      if (e.code === "Space" || e.key === " ") {
        e.preventDefault();
        ax.toggleFreeze?.();
        return;
      }
      const k = e.key.toLowerCase();
      if (k === "r") {
        e.preventDefault();
        ax.resetActiveView?.();
      } else if (k === "a") {
        e.preventDefault();
        ax.autoFitYOnce?.();
      } else if (k === "d") {
        e.preventDefault();
        const p = ax.activePage?.();
        if (p) ax.updatePageSetting?.({ dynamicY: !p.dynamicY });
      } else if (k === "c") {
        e.preventDefault();
        ax.clearActivePage?.();
      } else if (k === "t") {
        e.preventDefault();
        const p = ax.activePage?.();
        if (p?.trigger?.enabled) ax.armTrigger?.();
      }
    });
  }

  // src/debug/live.ts
  async function refreshLiveStatus() {
    const { json } = await api("/api/live/status");
    const active = json.data?.active || null;
    if (!active) {
      userPausedPolling = false;
      setDebugMode(false, null);
      syncFirmwareMatchUi();
      return;
    }
    setDebugMode(true, active);
    syncFirmwareMatchUi();
    if (active.elf_path && !state.elfPath) {
      state.elfPath = active.elf_path;
      await loadSymbols();
    }
    await loadWhitelist();
    if (state.elfPath) {
      await hydrateUnresolvedWatchItems();
    }
    if (!state.polling && !userPausedPolling) {
      startPolling();
    }
    const sidQs = active.session_id ? `?session_id=${encodeURIComponent(active.session_id)}` : "";
    const { json: dbg } = await api(`/api/debug/state${sidQs}`);
    if (dbg.ok && dbg.data) {
      renderDebugSnapshot(dbg.data);
    } else {
      updateRunControls();
      logEvent(`Debug state read failed: ${dbg.error?.message || "probe error"}`, "error");
    }
  }
  async function loadWhitelist() {
    const { json } = await api("/api/live/whitelist");
    state.whitelist = json.ok && json.data ? json.data : { rules: [] };
    renderTuneCards();
  }
  var loadSymbolsSeq = 0;
  function invalidatePendingSymbolLoads() {
    loadSymbolsSeq += 1;
    addrSymbolCache.clear();
    addrLookupInFlight.clear();
  }
  var addrSymbolCache = /* @__PURE__ */ new Map();
  var addrLookupInFlight = /* @__PURE__ */ new Set();
  var addrLookupTimer = null;
  function addrCacheKey(addr) {
    return `${state.elfPath}|${addr >>> 0}`;
  }
  function lookupCachedAddrSymbol(addr) {
    if (!state.elfPath || addr === null || addr === void 0 || addr >>> 0 === 0) return null;
    return addrSymbolCache.get(addrCacheKey(addr)) || null;
  }
  function formatAddrWithHint(addr, prefixData) {
    const u = addr >>> 0;
    const hex = `0x${u.toString(16).toUpperCase().padStart(8, "0")}`;
    const hint = lookupCachedAddrSymbol(u);
    if (!hint) return hex;
    const off = hint.offset ? `+0x${hint.offset.toString(16)}` : "";
    if (hint.kind === "function") return `${hex} ${hint.name}${off}`;
    return `${hex} ${prefixData ? "&" : ""}${hint.name}${off}`;
  }
  function scheduleWatchAddressLookups() {
    if (!state.elfPath || addrLookupTimer !== null) return;
    addrLookupTimer = window.setTimeout(async () => {
      addrLookupTimer = null;
      if (!state.elfPath) return;
      const reqElf = state.elfPath;
      const pending = [];
      const seen = /* @__PURE__ */ new Set();
      const collect = (nodes) => {
        for (const w of nodes) {
          let candidate = null;
          if (w.is_pointer && w.rawBits !== null && w.rawBits !== void 0 && w.rawBits >>> 0 !== 0) {
            candidate = w.rawBits >>> 0;
          } else if (w.has_children && !scalarTypeForPoll(w) && w.address !== null && w.address !== void 0 && w.address >>> 0 !== 0) {
            candidate = w.address >>> 0;
          }
          if (candidate !== null && !seen.has(candidate)) {
            const key = `${reqElf}|${candidate}`;
            if (!addrSymbolCache.has(key) && !addrLookupInFlight.has(key)) {
              seen.add(candidate);
              pending.push(candidate);
              addrLookupInFlight.add(key);
            }
          }
          if (w.expanded && w.children?.length) collect(w.children);
        }
      };
      collect(state.watch1);
      collect(state.watch2);
      if (!pending.length) return;
      try {
        const { json } = await api("/api/symbols/lookup_addrs", {
          method: "POST",
          body: JSON.stringify({ elf_path: reqElf, addresses: pending })
        });
        const map = json.ok && json.data?.symbols || {};
        let foundAny = false;
        for (const addr of pending) {
          const key = `${reqElf}|${addr}`;
          const hexKey = `0x${(addr >>> 0).toString(16).padStart(8, "0")}`;
          const hit = map[hexKey] || null;
          addrSymbolCache.set(key, hit);
          if (hit) foundAny = true;
        }
        if (foundAny && state.elfPath === reqElf) {
          renderWatchTables();
        }
      } catch {
        for (const addr of pending) {
          addrSymbolCache.set(`${reqElf}|${addr}`, null);
        }
      } finally {
        for (const addr of pending) {
          addrLookupInFlight.delete(`${reqElf}|${addr}`);
        }
      }
    }, 40);
  }
  async function loadSymbols() {
    if (!state.elfPath) return;
    const seq = ++loadSymbolsSeq;
    const reqElf = state.elfPath;
    const { json } = await api("/api/symbols", {
      method: "POST",
      body: JSON.stringify({
        elf_path: reqElf,
        filter: $("symSearch").value.trim(),
        ram_only: $("symRamOnly").checked,
        scalar32_only: $("sym32Only").checked,
        limit: 120
      })
    });
    if (seq !== loadSymbolsSeq || state.elfPath !== reqElf) return;
    if (!json.ok) {
      $("symCount").textContent = `\u89E3\u6790\u5931\u8D25: ${json.error?.message || "error"}`;
      return;
    }
    const { artifact, total, matched, variables } = json.data;
    state.symbolsCache = variables || [];
    state.compiledBuildId = artifact?.build_id || null;
    state.compiledElfPath = reqElf;
    const nextSha = String(artifact?.elf_sha256 || "");
    if (nextSha && lastWatchElfSha256 && nextSha !== lastWatchElfSha256) {
      lastWatchElfSha256 = nextSha;
      void refreshAllWatchSymbols(true);
    } else if (nextSha) {
      lastWatchElfSha256 = nextSha;
    }
    rebindWatchVarsFromSymbols();
    $("symCount").textContent = `\u5339\u914D ${matched} / ${total}`;
    const dl = $("symbolDatalist");
    dl.replaceChildren();
    state.symbolsCache.slice(0, 60).forEach((v) => dl.appendChild(el("option", { value: v.name })));
    const id = artifact.identity ? `${artifact.identity.symbol}@0x${artifact.identity.address.toString(16).padStart(8, "0")}` : "\u65E0";
    $("elfMeta").replaceChildren(
      el("div", { text: `Compiler: ${artifact.compiler || "unknown"}` }),
      el("div", { class: "mono", text: `Identity: ${id}` }),
      el("div", { class: "mono muted", text: `SHA-256: ${(artifact.elf_sha256 || "").slice(0, 16)}\u2026` })
    );
    syncFirmwareMatchUi();
    const tbody = $("symTableBody");
    tbody.replaceChildren();
    for (const v of state.symbolsCache) {
      const addrStr = v.address !== null ? `0x${v.address.toString(16).padStart(8, "0")}` : "none";
      const typeHint = v.type_name ? ` (${v.type_name})` : "";
      tbody.appendChild(el("tr", {}, [
        el("td", { class: "mono", text: v.name, title: `${v.qualified_name}${typeHint}` }),
        el("td", { class: "mono muted", text: addrStr }),
        el("td", {}, [
          el("button", { type: "button", class: "btn btn-xs", text: "W1", onclick: () => addWatch(1, v) }),
          el("button", { type: "button", class: "btn btn-xs", text: "W2", style: "margin-left:2px", onclick: () => addWatch(2, v) })
        ])
      ]));
    }
  }
  function getWatchList(idx) {
    return idx === 2 ? state.watch2 : state.watch1;
  }
  function allWatchVars() {
    const map = /* @__PURE__ */ new Map();
    const walk = (nodes) => {
      for (const w of nodes) {
        const k = w.path || w.name;
        if (!map.has(k)) map.set(k, w);
        if (w.expanded && w.children?.length) walk(w.children);
      }
    };
    walk(state.watch1);
    walk(state.watch2);
    return Array.from(map.values());
  }
  function scalarTypeForPoll(w) {
    if (w.is_pointer) return "u32";
    const st = (w.scalar_type || "").toLowerCase();
    if (["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st)) return st;
    return null;
  }
  function getPollKey(w) {
    if (w.poll_key) return w.poll_key;
    const st = scalarTypeForPoll(w);
    if (!st || w.address === null || w.address === void 0) return null;
    if (w.path && w.path !== w.name) {
      return `0x${w.address.toString(16)}:${st}`;
    }
    if (w.is_pointer) {
      return `0x${w.address.toString(16)}:u32`;
    }
    return w.name;
  }
  function allPollTargets() {
    const out = [];
    const seen = /* @__PURE__ */ new Set();
    const walk = (nodes) => {
      for (const w of nodes) {
        const st = scalarTypeForPoll(w);
        if (st && w.address !== null && w.address !== void 0) {
          const key = getPollKey(w);
          if (key && !seen.has(key)) {
            seen.add(key);
            out.push({ key, node: w });
          }
        }
        if (w.expanded && w.children?.length) walk(w.children);
      }
    };
    walk(state.watch1);
    walk(state.watch2);
    return out;
  }
  function applyResolvedSymbolToWatch(w, sym) {
    if (!sym) return false;
    const isPtr = Boolean(sym.is_pointer) || Boolean(sym.type_name && /\*\s*$/.test(sym.type_name));
    const nextAddr = sym.address ?? w.address ?? null;
    const nextScalar = sym.scalar_type || (isPtr ? "u32" : w.scalar_type || "?");
    const nextTypeName = sym.type_name || w.type_name || null;
    const nextTypeId = sym.type_id ?? w.type_id ?? null;
    const nextHasChildren = Boolean(sym.has_children) || Boolean(w.has_children);
    const nextBitfield = Boolean(sym.is_bitfield) || Boolean(w.is_bitfield);
    const nextFnPtr = Boolean(sym.is_function_pointer) || Boolean(w.is_function_pointer);
    const nextEnums = Array.isArray(sym.enum_values) && sym.enum_values.length ? sym.enum_values : w.enum_values;
    const changed = nextAddr !== w.address || nextScalar !== w.scalar_type || nextTypeName !== w.type_name || nextTypeId !== w.type_id || nextHasChildren !== Boolean(w.has_children) || isPtr !== Boolean(w.is_pointer) || nextBitfield !== Boolean(w.is_bitfield) || nextFnPtr !== Boolean(w.is_function_pointer) || nextEnums !== w.enum_values;
    w.address = nextAddr;
    w.scalar_type = nextScalar;
    w.type_name = nextTypeName;
    w.type_id = nextTypeId;
    w.has_children = nextHasChildren;
    w.is_pointer = isPtr;
    w.is_bitfield = nextBitfield;
    w.is_function_pointer = nextFnPtr;
    w.enum_values = nextEnums;
    return changed;
  }
  function isWatchUnresolved(w) {
    return w.address === null || w.address === void 0 || (w.type_id === null || w.type_id === void 0) && (w.scalar_type === "?" || !w.scalar_type);
  }
  var lastWatchElfSha256 = "";
  var writingWatchKeys = /* @__PURE__ */ new Set();
  async function resolveSymbolFromElf(name, force = false) {
    const trimmed = name.trim();
    if (!trimmed) return null;
    if (!force) {
      const cached = state.symbolsCache.find(
        (s) => (s.qualified_name === trimmed || s.name === trimmed) && (s.address != null || s.type_id != null)
      );
      if (cached) return cached;
    }
    if (!state.elfPath) return null;
    const { json } = await api("/api/symbols", {
      method: "POST",
      body: JSON.stringify({
        elf_path: state.elfPath,
        filter: trimmed,
        ram_only: false,
        scalar32_only: false,
        limit: 100
      })
    });
    if (!json.ok || !Array.isArray(json.data?.variables)) return null;
    const exacts = json.data.variables.filter((s) => s.qualified_name === trimmed || s.name === trimmed);
    if (!exacts.length) return null;
    return exacts.find((s) => s.address != null && (s.has_children || s.type_id != null)) || exacts.find((s) => s.address != null) || exacts[0];
  }
  async function refreshExpandedChildren(node) {
    if (!state.elfPath || !node.expanded || node.type_id === null || node.type_id === void 0) return;
    let baseAddr = node.address;
    let deref = false;
    if (node.is_pointer) {
      deref = true;
      if (node.rawBits === null || node.rawBits === void 0 || node.rawBits === 0) return;
      baseAddr = node.rawBits >>> 0;
    }
    if (baseAddr === null || baseAddr === void 0) return;
    const prevByName = /* @__PURE__ */ new Map();
    for (const ch of node.children || []) {
      prevByName.set(ch.name, ch);
    }
    const { json } = await api("/api/symbols/members", {
      method: "POST",
      body: JSON.stringify({
        elf_path: state.elfPath,
        type_id: node.type_id,
        base_address: baseAddr,
        prefix: node.path || node.name,
        deref
      })
    });
    if (!json.ok) return;
    const members = json.data?.members || [];
    node.children = members.map((m, mi) => {
      const prev = prevByName.get(m.name);
      const st = m.scalar_type || (m.is_pointer ? "u32" : "?");
      const pollKey = m.address !== null && m.address !== void 0 && ["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st) ? `0x${m.address.toString(16)}:${st}` : null;
      const child = {
        name: m.name,
        path: m.path,
        address: m.address ?? null,
        scalar_type: st,
        type_name: m.type_name || null,
        type_id: m.type_id ?? null,
        has_children: Boolean(m.has_children),
        is_pointer: Boolean(m.is_pointer),
        is_bitfield: Boolean(m.is_bitfield),
        is_function_pointer: Boolean(m.is_function_pointer),
        enum_values: Array.isArray(m.enum_values) && m.enum_values.length ? m.enum_values : void 0,
        expanded: Boolean(prev?.expanded),
        loading: false,
        children: prev?.children,
        error_text: null,
        poll_key: pollKey,
        color: prev?.color || PALETTE[(mi + 1) % PALETTE.length],
        latestVal: null,
        rawBits: null,
        rawHex: "\u2014",
        quality: "\u2014"
      };
      return child;
    });
    for (const ch of node.children) {
      if (ch.expanded && ch.has_children) {
        await refreshExpandedChildren(ch);
      }
    }
  }
  async function refreshAllWatchSymbols(force = false) {
    if (!state.elfPath) return;
    const allRoots = [...state.watch1, ...state.watch2];
    if (!allRoots.length) return;
    const uniqueNames = Array.from(new Set(allRoots.map((w) => w.path || w.name)));
    let updated = false;
    for (const nm of uniqueNames) {
      const sym = await resolveSymbolFromElf(nm, force);
      if (!sym) continue;
      for (const w of allRoots) {
        if ((w.path || w.name) !== nm) continue;
        const oldAddr = w.address;
        const oldTypeId = w.type_id;
        if (applyResolvedSymbolToWatch(w, sym)) {
          updated = true;
        }
        if (w.expanded && w.has_children && (force || oldAddr !== w.address || oldTypeId !== w.type_id)) {
          await refreshExpandedChildren(w);
          updated = true;
        } else if (!w.expanded && (oldAddr !== w.address || oldTypeId !== w.type_id)) {
          w.children = void 0;
        }
      }
    }
    if (updated) {
      renderWatchTables();
      pollOnce();
    }
  }
  async function hydrateUnresolvedWatchItems() {
    if (!state.elfPath) return;
    const allRoots = [...state.watch1, ...state.watch2].filter(isWatchUnresolved);
    if (!allRoots.length) return;
    const uniqueNames = Array.from(new Set(allRoots.map((w) => w.path || w.name)));
    let updated = false;
    for (const nm of uniqueNames) {
      const sym = await resolveSymbolFromElf(nm);
      if (!sym) continue;
      for (const w of allRoots) {
        if ((w.path || w.name) === nm && applyResolvedSymbolToWatch(w, sym)) {
          updated = true;
        }
      }
    }
    if (updated) {
      renderWatchTables();
      pollOnce();
    }
  }
  function addWatch(idx, symObj) {
    const list = getWatchList(idx);
    const key = symObj.path || symObj.name;
    const existing = list.find((w) => (w.path || w.name) === key);
    if (existing) {
      if (applyResolvedSymbolToWatch(existing, symObj)) {
        renderWatchTables();
      }
      if (state.activeSession) activateTab(idx === 2 ? "rtab-w2" : "rtab-w1");
      return;
    }
    const isPtr = Boolean(symObj.is_pointer) || Boolean(symObj.type_name && /\*\s*$/.test(symObj.type_name));
    const node = {
      name: symObj.name,
      path: symObj.name,
      address: symObj.address ?? null,
      scalar_type: symObj.scalar_type || (isPtr ? "u32" : "?"),
      type_name: symObj.type_name || null,
      type_id: symObj.type_id ?? null,
      has_children: Boolean(symObj.has_children),
      is_pointer: isPtr,
      is_bitfield: Boolean(symObj.is_bitfield),
      is_function_pointer: Boolean(symObj.is_function_pointer),
      enum_values: Array.isArray(symObj.enum_values) && symObj.enum_values.length ? symObj.enum_values : void 0,
      expanded: false,
      loading: false,
      children: void 0,
      error_text: null,
      poll_key: null,
      color: PALETTE[(state.watch1.length + state.watch2.length) % PALETTE.length],
      latestVal: null,
      rawBits: null,
      rawHex: "\u2014",
      quality: "\u2014"
    };
    list.push(node);
    renderWatchTables();
    scheduleSaveWorkspaceMemory();
    if (state.activeSession) activateTab(idx === 2 ? "rtab-w2" : "rtab-w1");
    if (isWatchUnresolved(node) && state.elfPath) {
      resolveSymbolFromElf(node.name).then((sym) => {
        if (sym && applyResolvedSymbolToWatch(node, sym)) {
          renderWatchTables();
          pollOnce();
        }
      });
    }
  }
  function makeWatchTypeIcon(w) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 14 14");
    svg.setAttribute("width", "14");
    svg.setAttribute("height", "14");
    svg.setAttribute("aria-hidden", "true");
    svg.classList.add("keil-ico");
    const cube = (cx, cy, s, top, left, right) => {
      const p1 = document.createElementNS(ns, "polygon");
      p1.setAttribute("points", `${cx},${cy - s} ${cx + s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx - s},${cy - s * 0.35}`);
      p1.setAttribute("fill", top);
      const p2 = document.createElementNS(ns, "polygon");
      p2.setAttribute("points", `${cx - s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx},${cy + s} ${cx - s},${cy + s * 0.4}`);
      p2.setAttribute("fill", left);
      const p3 = document.createElementNS(ns, "polygon");
      p3.setAttribute("points", `${cx + s},${cy - s * 0.35} ${cx},${cy + s * 0.25} ${cx},${cy + s} ${cx + s},${cy + s * 0.4}`);
      p3.setAttribute("fill", right);
      svg.append(p1, p2, p3);
    };
    if (w.has_children || w.is_pointer) {
      cube(5, 5, 3.2, "#fde68a", "#eab308", "#ca8a04");
      cube(9, 8.5, 3.4, "#c4b5fd", "#7c6fa0", "#5b507a");
    } else {
      cube(7, 7, 4, "#93c5fd", "#3b82f6", "#1d4ed8");
    }
    return svg;
  }
  async function toggleWatchExpand(idx, w) {
    if (!w.has_children) return;
    if (w.expanded) {
      w.expanded = false;
      renderWatchTables();
      return;
    }
    w.expanded = true;
    if (w.children && !w.is_pointer) {
      renderWatchTables();
      pollOnce();
      return;
    }
    if (!state.elfPath || w.type_id === null || w.type_id === void 0) {
      w.error_text = "<no type info>";
      w.children = [];
      renderWatchTables();
      return;
    }
    let baseAddr = w.address;
    let deref = false;
    if (w.is_pointer) {
      deref = true;
      const ptrVal = w.rawBits;
      if (ptrVal === null || ptrVal === void 0) {
        w.error_text = "<awaiting sample>";
        w.children = [];
        renderWatchTables();
        return;
      }
      if (ptrVal === 0) {
        w.error_text = "<NULL>";
        w.children = [];
        renderWatchTables();
        return;
      }
      baseAddr = ptrVal >>> 0;
    }
    if (baseAddr === null || baseAddr === void 0) {
      w.error_text = "<no address>";
      w.children = [];
      renderWatchTables();
      return;
    }
    w.loading = true;
    w.error_text = null;
    renderWatchTables();
    const { json } = await api("/api/symbols/members", {
      method: "POST",
      body: JSON.stringify({
        elf_path: state.elfPath,
        type_id: w.type_id,
        base_address: baseAddr,
        prefix: w.path || w.name,
        deref
      })
    });
    w.loading = false;
    if (!json.ok) {
      w.error_text = json.error?.message || "<expand failed>";
      w.children = [];
      renderWatchTables();
      return;
    }
    const members = json.data?.members || [];
    w.children = members.map((m, mi) => {
      const st = m.scalar_type || (m.is_pointer ? "u32" : "?");
      const pollKey = m.address !== null && m.address !== void 0 && ["i32", "u32", "f32", "i16", "u16", "i8", "u8"].includes(st) ? `0x${m.address.toString(16)}:${st}` : null;
      return {
        name: m.name,
        path: m.path,
        address: m.address ?? null,
        scalar_type: st,
        type_name: m.type_name || null,
        type_id: m.type_id ?? null,
        has_children: Boolean(m.has_children),
        is_pointer: Boolean(m.is_pointer),
        is_bitfield: Boolean(m.is_bitfield),
        is_function_pointer: Boolean(m.is_function_pointer),
        enum_values: Array.isArray(m.enum_values) && m.enum_values.length ? m.enum_values : void 0,
        expanded: false,
        loading: false,
        children: void 0,
        error_text: null,
        poll_key: pollKey,
        color: PALETTE[(mi + 1) % PALETTE.length],
        latestVal: null,
        rawBits: null,
        rawHex: "\u2014",
        quality: "\u2014"
      };
    });
    renderWatchTables();
    scheduleWatchAddressLookups();
    pollOnce();
  }
  function findEnumLabel(w) {
    const enums = w.enum_values;
    if (!enums || !enums.length) return null;
    let numVal = typeof w.latestVal === "number" ? w.latestVal : null;
    if (numVal === null && w.rawBits !== null && w.rawBits !== void 0) {
      numVal = w.rawBits;
    }
    if (numVal === null) return null;
    const target = Math.trunc(numVal);
    const hit = enums.find(([v]) => v === target);
    return hit ? hit[1] : null;
  }
  function formatHexByScalar(rawBits, scalarType) {
    if (rawBits === null || rawBits === void 0) return "\u2014";
    const st = (scalarType || "").toLowerCase();
    const width = st === "u8" || st === "i8" ? 2 : st === "u16" || st === "i16" ? 4 : 8;
    return `0x${(rawBits >>> 0).toString(16).toUpperCase().padStart(width, "0")}`;
  }
  function formatEditableVal(w) {
    if (w.is_pointer) {
      if (w.rawBits !== null && w.rawBits !== void 0) {
        return `0x${(w.rawBits >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
      }
      return "\u2014";
    }
    if (w.has_children && !scalarTypeForPoll(w)) {
      return w.address !== null && w.address !== void 0 ? `0x${(w.address >>> 0).toString(16).toUpperCase().padStart(8, "0")}` : "\u2014";
    }
    if (state.hexDisplay && w.rawBits !== null && w.rawBits !== void 0) {
      return formatHexByScalar(w.rawBits, w.scalar_type);
    }
    if (typeof w.latestVal === "number") return Number(w.latestVal.toPrecision(6)).toString();
    return "\u2014";
  }
  function formatVal(w) {
    if (w.is_pointer) {
      if (w.rawBits !== null && w.rawBits !== void 0) {
        return formatAddrWithHint(w.rawBits, true);
      }
      return "\u2014";
    }
    if (w.has_children && !scalarTypeForPoll(w)) {
      return w.address !== null && w.address !== void 0 ? formatAddrWithHint(w.address, true) : "\u2014";
    }
    const enumLabel = findEnumLabel(w);
    if (state.hexDisplay && w.rawBits !== null && w.rawBits !== void 0) {
      const hex = formatHexByScalar(w.rawBits, w.scalar_type);
      return enumLabel ? `${hex} ${enumLabel}` : hex;
    }
    if (typeof w.latestVal === "number") {
      const num = Number(w.latestVal.toPrecision(6)).toString();
      return enumLabel ? `${num} (${enumLabel})` : num;
    }
    return "\u2014";
  }
  function parseWatchInputValue(raw, scalarType, enumValues) {
    const s = raw.trim();
    if (!s) return null;
    if (enumValues?.length) {
      const exact = enumValues.find(([, name]) => name.toLowerCase() === s.toLowerCase());
      if (exact) return exact[0];
    }
    if (/^0x[0-9a-f]+$/i.test(s)) {
      const bits = Number.parseInt(s, 16);
      if (!Number.isFinite(bits)) return null;
      if (scalarType === "f32" && (state.hexDisplay || s.length === 10)) {
        const buf = new ArrayBuffer(4);
        const dv = new DataView(buf);
        dv.setUint32(0, bits >>> 0, true);
        const f = dv.getFloat32(0, true);
        return Number.isFinite(f) ? f : null;
      }
      if (scalarType === "i32") return bits | 0;
      if (scalarType === "i16") return bits << 16 >> 16;
      if (scalarType === "i8") return bits << 24 >> 24;
      return bits >>> 0;
    }
    const n = Number(s);
    return Number.isFinite(n) ? n : null;
  }
  async function commitWatchInlineWrite(w, newValue, rule) {
    if (!isDebugStateKnown()) {
      logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u5DF2\u4E2D\u6B62\u5199\u5165 Watch \u53D8\u91CF\u3002", "error");
      renderWatchTables();
      return;
    }
    const key = w.path || w.name;
    const session_id = state.activeSession?.session_id;
    writingWatchKeys.add(key);
    try {
      if (rule && state.activeSession?.state === "live_tune_authorized") {
        const opMode = $("tuneOpModeInput")?.value.trim() || void 0;
        const { json: json2 } = await api("/api/live/tune", {
          method: "POST",
          body: JSON.stringify({
            session_id,
            variable: w.name,
            expect_raw_bits: w.rawBits ?? void 0,
            expect_value: typeof w.latestVal === "number" ? w.latestVal : void 0,
            new_value: newValue,
            mode: rule.require_coop ? "firmware_cooperative" : "direct_ram",
            operating_mode: opMode
          })
        });
        if (!json2.ok) {
          const msg = `Tune rejected (${w.name}): ${json2.error?.code || ""} ${json2.error?.message || ""}`;
          logEvent(msg, "error");
          appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
          renderWatchTables();
          return;
        }
        addReceipt(json2.data);
        w.latestVal = json2.data.readback_value ?? w.latestVal;
        logEvent(`Tune ${json2.data.status}: ${json2.data.variable} \u2192 ${json2.data.readback_value}`, "ok");
        renderWatchTables();
        return;
      }
      const { json } = await api("/api/debug/write_var", {
        method: "POST",
        body: JSON.stringify({
          session_id,
          variable: w.poll_key || w.path || w.name,
          new_value: newValue
        })
      });
      if (!json.ok) {
        const msg = `Write rejected (${w.name}): ${json.error?.code || ""} ${json.error?.message || ""}`;
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
        renderWatchTables();
        return;
      }
      const d = json.data;
      if (typeof d.readback_value === "number") w.latestVal = d.readback_value;
      if (Array.isArray(d.raw_bytes) && d.raw_bytes.length === 4) {
        w.rawBits = new DataView(new Uint8Array(d.raw_bytes).buffer).getUint32(0, true);
      }
      if (typeof d.raw_hex === "string") w.rawHex = d.raw_hex;
      logEvent(`Write ${w.name} = ${d.readback_value ?? newValue}`, "ok");
      renderWatchTables();
    } finally {
      writingWatchKeys.delete(key);
    }
    pollOnce();
  }
  function makeWatchValButton(idx, w, valCell, rule) {
    const formattedVal = formatVal(w);
    const writeBlocked = Boolean(state.activeSession) && !isDebugStateKnown();
    const cls = rule ? "watch-val-btn tunable" : "watch-val-btn";
    const btn = el("button", {
      type: "button",
      class: cls,
      title: writeBlocked ? "\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u6682\u4E0D\u53EF\u5199\u5165" : `${formattedVal}\uFF08\u70B9\u51FB\u76F4\u63A5\u7F16\u8F91\uFF0C\u56DE\u8F66\u6216\u5931\u7126\u5199\u5165\uFF0CEsc \u53D6\u6D88\uFF09`,
      text: formattedVal,
      onclick: () => beginWatchInlineEdit(idx, w, valCell, rule)
    });
    btn.disabled = writeBlocked;
    return btn;
  }
  function beginWatchInlineEdit(idx, w, valCell, rule) {
    if (!state.activeSession) return;
    if (!isDebugStateKnown()) {
      logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u5DF2\u7981\u6B62\u7F16\u8F91\u6216\u5199\u5165 Watch \u53D8\u91CF\u3002", "error");
      return;
    }
    if (state.editingWatch && state.editingWatch.idx === idx && state.editingWatch.name === (w.path || w.name)) return;
    const formatted = formatEditableVal(w);
    const initialText = formatted === "\u2014" ? "" : formatted;
    state.editingWatch = { idx, name: w.path || w.name, initialText };
    const input = el("input", {
      type: "text",
      class: "watch-inline-input mono",
      value: initialText,
      "aria-label": `\u7F16\u8F91 ${w.name} \u503C`
    });
    valCell.replaceChildren(input);
    input.focus();
    input.select();
    let done = false;
    const finish = (shouldCommit) => {
      if (done) return;
      done = true;
      const text = input.value.trim();
      state.editingWatch = null;
      valCell.replaceChildren(makeWatchValButton(idx, w, valCell, rule));
      if (!shouldCommit || text === "" || text === initialText) {
        return;
      }
      const parsed = parseWatchInputValue(text, w.scalar_type, w.enum_values);
      if (parsed === null) {
        logEvent(`\u65E0\u6548\u6570\u503C: '${text}' (${w.name})`, "error");
        return;
      }
      commitWatchInlineWrite(w, parsed, rule);
    };
    input.addEventListener("keydown", (e) => {
      if (e.isComposing) return;
      if (e.key === "Enter") {
        e.preventDefault();
        finish(true);
      } else if (e.key === "Escape") {
        e.preventDefault();
        finish(false);
      }
    });
    input.addEventListener("blur", () => finish(true));
  }
  function formatWatchTypeLabel(w) {
    if (w.type_name) return w.type_name;
    return w.scalar_type || "?";
  }
  function flattenWatchRows(list, depth = 0, out = []) {
    list.forEach((w, i) => {
      const key = w.path || w.name;
      out.push({ kind: "var", key, node: w, depth, isLast: i === list.length - 1 });
      if (w.expanded) {
        if (w.loading) {
          out.push({ kind: "info", key: `${key}::__loading`, text: "<loading\u2026>", depth: depth + 1, isLast: true });
        } else if (w.error_text) {
          out.push({ kind: "info", key: `${key}::__err`, text: w.error_text, depth: depth + 1, isLast: true });
        } else if (w.children && w.children.length > 0) {
          flattenWatchRows(w.children, depth + 1, out);
        } else if (w.children && w.children.length === 0) {
          out.push({ kind: "info", key: `${key}::__empty`, text: "<no members>", depth: depth + 1, isLast: true });
        }
      }
    });
    return out;
  }
  function watchRowShape(row) {
    if (row.kind !== "var" || !row.node) return row.kind;
    const w = row.node;
    return `${w.has_children ? 1 : 0}:${w.is_pointer ? 1 : 0}:${w.expanded ? 1 : 0}:${scalarTypeForPoll(w) ? 1 : 0}`;
  }
  function renderWatchTable(idx, tbodyId) {
    const tbody = $(tbodyId);
    if (!tbody) return;
    const list = getWatchList(idx);
    const flat = flattenWatchRows(list);
    const existingRows = Array.from(tbody.querySelectorAll("tr"));
    const sameShape = existingRows.length === flat.length && existingRows.every((r, i) => r.dataset.watchKey === flat[i].key && r.dataset.watchShape === watchRowShape(flat[i]));
    if (sameShape) {
      flat.forEach((row, i) => {
        if (row.kind !== "var" || !row.node) return;
        const w = row.node;
        const tr = existingRows[i];
        const valCell = tr.children[1];
        const typeCell = tr.children[2];
        const tLabel = formatWatchTypeLabel(w);
        if (typeCell) {
          typeCell.textContent = tLabel;
          typeCell.title = tLabel;
        }
        if (!valCell) return;
        const isEditingThis = state.editingWatch?.idx === idx && state.editingWatch?.name === (w.path || w.name);
        if (isEditingThis) return;
        const rule = (state.whitelist.rules || []).find((r) => r.symbol === (w.path || w.name));
        const formattedVal = formatVal(w);
        valCell.title = formattedVal;
        const isCompositeAddr = Boolean(w.has_children && !scalarTypeForPoll(w));
        if (isCompositeAddr) {
          valCell.textContent = formattedVal;
          return;
        }
        const btn = valCell.querySelector("button.watch-val-btn");
        const writeBlocked = Boolean(state.activeSession) && !isDebugStateKnown();
        if (btn) {
          btn.className = rule ? "watch-val-btn tunable" : "watch-val-btn";
          btn.textContent = formattedVal;
          btn.disabled = writeBlocked;
          btn.title = writeBlocked ? "\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u6682\u4E0D\u53EF\u5199\u5165" : `${formattedVal}\uFF08\u70B9\u51FB\u76F4\u63A5\u7F16\u8F91\uFF0C\u56DE\u8F66\u6216\u5931\u7126\u5199\u5165\uFF0CEsc \u53D6\u6D88\uFF09`;
        } else {
          valCell.replaceChildren(makeWatchValButton(idx, w, valCell, rule));
        }
      });
      return;
    }
    if (state.editingWatch?.idx === idx && !flat.some((f) => f.kind === "var" && f.key === state.editingWatch?.name)) {
      state.editingWatch = null;
    }
    tbody.replaceChildren();
    for (const row of flat) {
      if (row.kind === "info") {
        const indentPx2 = Math.max(0, (row.depth - 1) * 14);
        tbody.appendChild(el("tr", { "data-watch-key": row.key, class: "keil-csl-local" }, [
          el("td", { colspan: "4" }, [
            el("div", { class: "keil-tree-cell", style: `padding-inline-start:${indentPx2}px` }, [
              el("span", { class: "keil-tree-branch", text: "\u2514", "aria-hidden": "true" }),
              el("span", { class: "muted small mono keil-opt-out", text: row.text || "" })
            ])
          ])
        ]));
        continue;
      }
      const w = row.node;
      const rule = (state.whitelist.rules || []).find((r) => r.symbol === (w.path || w.name));
      const formattedVal = formatVal(w);
      const isCompositeAddr = Boolean(w.has_children && !scalarTypeForPoll(w));
      const valCell = isCompositeAddr ? el("td", { class: "mono watch-struct-addr", text: formattedVal, title: formattedVal }) : el("td", { class: "mono", title: formattedVal });
      if (!isCompositeAddr) valCell.appendChild(makeWatchValButton(idx, w, valCell, rule));
      const indentPx = row.depth * 14;
      const toggleEl = w.has_children ? el("button", {
        type: "button",
        class: "keil-tree-toggle",
        text: w.expanded ? "\u2212" : "+",
        "aria-expanded": w.expanded ? "true" : "false",
        "aria-label": `${w.expanded ? "\u6298\u53E0" : "\u5C55\u5F00"} ${w.name}`,
        onclick: (e) => {
          e.stopPropagation();
          toggleWatchExpand(idx, w);
        }
      }) : el("span", { class: "keil-tree-spacer", "aria-hidden": "true" });
      const nameChildren = [];
      if (row.depth > 0) {
        nameChildren.push(el("span", { class: "keil-tree-branch", text: row.isLast ? "\u2514" : "\u251C", "aria-hidden": "true" }));
      }
      nameChildren.push(toggleEl);
      nameChildren.push(makeWatchTypeIcon(w));
      nameChildren.push(el("span", { class: "keil-tree-label mono", text: w.name }));
      const tLabel = formatWatchTypeLabel(w);
      const watchExpr = w.path || w.name;
      const actionCell = row.depth === 0 ? el("td", { style: "white-space:nowrap" }, [
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\u{1F4C8}",
          title: "\u6DFB\u52A0\u5230\u793A\u6CE2\u5668",
          onclick: () => addWatchVarToScope(w)
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\u25C6",
          title: "\u8BBE\u4E3A\u6570\u636E\u65AD\u70B9 (Watchpoint)\u2026",
          onclick: () => openBreakpointsDialog({
            expression: watchExpr,
            access: "write",
            size: 1,
            size_unit: "objects"
          })
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\xD7",
          onclick: () => {
            if (idx === 2) state.watch2 = state.watch2.filter((x) => (x.path || x.name) !== row.key);
            else state.watch1 = state.watch1.filter((x) => (x.path || x.name) !== row.key);
            renderWatchTables();
            scheduleSaveWorkspaceMemory();
          }
        })
      ]) : el("td", { style: "white-space:nowrap" }, [
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\u25C6",
          title: "\u8BBE\u4E3A\u6570\u636E\u65AD\u70B9 (Watchpoint)\u2026",
          onclick: () => openBreakpointsDialog({
            expression: watchExpr,
            access: "write",
            size: 1,
            size_unit: "objects"
          })
        })
      ]);
      tbody.appendChild(el("tr", {
        "data-watch-key": row.key,
        "data-watch-shape": watchRowShape(row),
        class: row.depth > 0 ? "keil-csl-local" : "",
        oncontextmenu: (e) => {
          e.preventDefault();
          openBreakpointsDialog({
            expression: watchExpr,
            access: "write",
            size: 1,
            size_unit: "objects"
          });
        }
      }, [
        el("td", {
          title: w.address != null ? `${w.path || w.name} @ 0x${w.address.toString(16).padStart(8, "0")}` : w.path || w.name,
          ondblclick: () => {
            if (w.has_children) toggleWatchExpand(idx, w);
          }
        }, [
          el("div", { class: "keil-tree-cell", style: `padding-inline-start:${indentPx}px` }, nameChildren)
        ]),
        valCell,
        el("td", { class: "muted", text: tLabel, title: tLabel }),
        actionCell
      ]));
    }
  }
  function renderWatchTables() {
    renderWatchTable(1, "watch1Body");
    renderWatchTable(2, "watch2Body");
  }
  var pollInFlight = false;
  var userPausedPolling = false;
  var lastPollQuality = "valid";
  var memAddrUserEdited = false;
  function getFirmwareMatchState() {
    if (!state.activeSession) return "idle";
    const compiled = state.compiledBuildId || "";
    const running = state.activeSession.artifact_build_id || "";
    if (compiled && running && compiled !== running) return "mismatch";
    if (!state.activeSession.identity_source) return "unverified";
    return "matched";
  }
  function syncFirmwareMatchUi() {
    const fwState = getFirmwareMatchState();
    const compiledShort = state.compiledBuildId ? state.compiledBuildId.slice(0, 12) : "\u672A\u77E5";
    const runningShort = state.activeSession?.artifact_build_id ? String(state.activeSession.artifact_build_id).slice(0, 12) : "\u672A\u77E5";
    const meta = document.getElementById("elfMeta");
    if (meta) {
      let badge = document.getElementById("firmwareMatchBadge");
      if (!badge) {
        badge = el("div", { id: "firmwareMatchBadge", class: "small" });
        meta.appendChild(badge);
      }
      if (fwState === "mismatch") {
        badge.textContent = `\u26A0 \u56FA\u4EF6\u5C1A\u672A\u5339\u914D\uFF1A\u5DF2\u7F16\u8BD1\u5019\u9009 (${compiledShort}) \u2260 \u8BBE\u5907\u8FD0\u884C (${runningShort})\uFF0C\u8BF7\u5148\u70E7\u5F55\u540E\u518D\u8C03\u53C2`;
        badge.style.color = "var(--warn)";
      } else if (fwState === "unverified") {
        badge.textContent = "\u2139 \u672A\u8BFB\u53D6\u5230\u8BBE\u5907\u56FA\u4EF6\u6807\u8BC6\uFF1A\u4EC5\u5141\u8BB8\u88AB\u52A8\u89C2\u6D4B\uFF0C\u7981\u6B62\u57FA\u4E8E\u5730\u5740\u4E3B\u52A8\u5199\u5165";
        badge.style.color = "var(--warn)";
      } else if (fwState === "matched") {
        badge.textContent = `\u2713 \u56FA\u4EF6\u5DF2\u5339\u914D (${runningShort})`;
        badge.style.color = "var(--ok)";
      } else if (state.compiledBuildId) {
        badge.textContent = `\u5019\u9009\u56FA\u4EF6: ${compiledShort}\uFF08\u672A\u8FDE\u63A5\u8BBE\u5907\uFF09`;
        badge.style.color = "var(--muted)";
      } else {
        badge.textContent = "";
      }
    }
    const dbgBadge = document.getElementById("dbgModeBadge");
    if (dbgBadge && state.activeSession) {
      dbgBadge.title = fwState === "mismatch" ? "\u56FA\u4EF6\u5C1A\u672A\u5339\u914D\uFF0C\u5DF2\u7981\u7528\u4E3B\u52A8\u8C03\u53C2" : fwState === "unverified" ? "\u672A\u8BFB\u53D6\u5230\u8BBE\u5907\u56FA\u4EF6\u6807\u8BC6\uFF0C\u4EC5\u5141\u8BB8\u88AB\u52A8\u89C2\u6D4B" : `\u56FA\u4EF6\u5DF2\u5339\u914D (${runningShort})`;
    }
  }
  function unbindWatchChannels(preserveSelection = true) {
    stopPolling(false);
    state.samples = [];
    lastPollQuality = "valid";
    if (!preserveSelection) {
      state.watch1 = [];
      state.watch2 = [];
      renderWatchTables();
      return;
    }
    const clearNode = (nodes) => {
      for (const w of nodes) {
        w.address = null;
        w.type_id = null;
        w.type_name = null;
        w.has_children = false;
        w.is_function_pointer = false;
        w.enum_values = void 0;
        w.expanded = false;
        w.loading = false;
        w.children = [];
        w.latestVal = null;
        w.rawBits = null;
        w.rawHex = null;
        w.quality = null;
        w.error_text = null;
      }
    };
    clearNode(state.watch1);
    clearNode(state.watch2);
    renderWatchTables();
  }
  function rebindWatchVarsFromSymbols() {
    let changed = false;
    const matchList = (nodes) => {
      for (const w of nodes) {
        if (w.address !== null && w.address !== void 0) continue;
        const targetName = (w.path || w.name || "").trim();
        const sym = state.symbolsCache.find(
          (s) => s.qualified_name === targetName || s.name === w.name || s.name === targetName
        );
        if (sym) {
          if (applyResolvedSymbolToWatch(w, sym)) changed = true;
          if (w.error_text) {
            w.error_text = null;
            changed = true;
          }
        } else if (w.error_text !== "\u672A\u5728\u5F53\u524D\u56FA\u4EF6\u7B26\u53F7\u4E2D\u5339\u914D") {
          w.error_text = "\u672A\u5728\u5F53\u524D\u56FA\u4EF6\u7B26\u53F7\u4E2D\u5339\u914D";
          changed = true;
        }
      }
    };
    matchList(state.watch1);
    matchList(state.watch2);
    if (changed) renderWatchTables();
  }
  async function pollOnce() {
    if (pollInFlight) return;
    const targets = allPollTargets().filter(
      (t2) => t2.node.address !== null && t2.node.address !== void 0
    );
    const reqSessionId = state.activeSession?.session_id;
    if (!reqSessionId || !targets.length) return;
    const vars = targets.map((t2) => t2.key);
    const byAddr = /* @__PURE__ */ new Map();
    const byName = /* @__PURE__ */ new Map();
    for (const t2 of targets) {
      if (t2.node.address !== null && t2.node.address !== void 0) {
        const arr = byAddr.get(t2.node.address) || [];
        arr.push(t2.node);
        byAddr.set(t2.node.address, arr);
      }
      const nm = byName.get(t2.node.name) || [];
      nm.push(t2.node);
      byName.set(t2.node.name, nm);
    }
    pollInFlight = true;
    try {
      const { json } = await api("/api/live/poll", {
        method: "POST",
        body: JSON.stringify({ session_id: reqSessionId, vars })
      });
      if (!state.activeSession || state.activeSession.session_id !== reqSessionId) return;
      if (!json.ok) {
        logEvent(`Poll error: ${json.error?.message || "unknown"}`, "error");
        stopPolling();
        return;
      }
      const { batch, bus_reads } = json.data;
      const q = String(batch?.quality || "valid");
      if (q !== "valid" && lastPollQuality === "valid") {
        logEvent(`Live Watch \u91C7\u6837\u5F02\u5E38 (${q})\uFF0C\u7B49\u5F85\u63A2\u9488\u6062\u590D\u2026`, "error");
      } else if (q === "valid" && lastPollQuality !== "valid") {
        logEvent("Live Watch \u91C7\u6837\u5DF2\u6062\u590D\u3002", "ok");
      }
      lastPollQuality = q;
      state.batches += 1;
      state.busReads += bus_reads || 0;
      const point = { t: Date.now(), values: {} };
      for (const entry of batch.entries || []) {
        let rawBits = null;
        let rawHex = "\u2014";
        if (entry.raw_bytes?.length === 4) {
          rawBits = new DataView(new Uint8Array(entry.raw_bytes).buffer).getUint32(0, true);
          rawHex = `0x${rawBits.toString(16).padStart(8, "0")}`;
        } else if (entry.raw_bytes?.length === 2) {
          rawBits = new DataView(new Uint8Array(entry.raw_bytes).buffer).getUint16(0, true);
          rawHex = `0x${rawBits.toString(16).padStart(4, "0")}`;
        } else if (entry.raw_bytes?.length === 1) {
          rawBits = entry.raw_bytes[0];
          rawHex = `0x${rawBits.toString(16).padStart(2, "0")}`;
        }
        const val = entry.value && typeof entry.value.value === "number" ? entry.value.value : null;
        const matchedNodes = (typeof entry.address === "number" ? byAddr.get(entry.address) : void 0) || byName.get(entry.variable) || [];
        for (const w of matchedNodes) {
          const displayKey = w.path || w.name;
          if (val !== null) point.values[displayKey] = val;
          if (state.editingWatch && state.editingWatch.name === displayKey || writingWatchKeys.has(displayKey)) continue;
          w.latestVal = val;
          w.rawBits = rawBits;
          w.rawHex = rawHex;
          w.quality = batch.quality;
        }
      }
      state.samples.push(point);
      const cutoff = Date.now() - 15 * 1e3;
      while (state.samples.length && state.samples[0].t < cutoff) state.samples.shift();
      renderWatchTables();
      scheduleWatchAddressLookups();
    } catch (err) {
      logEvent(`Poll error: ${err}`, "error");
      stopPolling();
    } finally {
      pollInFlight = false;
    }
  }
  function startPolling(fromUser = false) {
    if (state.polling || !state.activeSession) return;
    if (fromUser) userPausedPolling = false;
    lastPollQuality = "valid";
    state.polling = true;
    $("pollToggleBtn").textContent = "\u23F8";
    const ms = Math.max(50, Math.round(1e3 / (Number($("hzSelect").value) || 10)));
    pollOnce();
    state.pollTimer = window.setInterval(pollOnce, ms);
  }
  function stopPolling(fromUser = false) {
    if (fromUser) userPausedPolling = true;
    state.polling = false;
    $("pollToggleBtn").textContent = "\u25B6";
    if (state.pollTimer) {
      clearInterval(state.pollTimer);
      state.pollTimer = null;
    }
  }
  async function stopDebugSessionForSwitch() {
    if (!state.activeSession) {
      stopPolling(false);
      return true;
    }
    try {
      const { json } = await api("/api/live/close", {
        method: "POST",
        body: JSON.stringify({ session_id: state.activeSession?.session_id })
      });
      if (!json.ok) {
        const code = json.error?.code || "";
        if (code !== "ProbeDisconnected" && code !== "SessionStale" && code !== "NotFound") {
          logEvent(`\u65AD\u5F00\u65E7\u5DE5\u7A0B\u8C03\u8BD5\u4F1A\u8BDD\u5931\u8D25\uFF1A${json.error?.message || code || "\u672A\u77E5\u9519\u8BEF"}`, "error");
          return false;
        }
      }
    } catch (error) {
      logEvent(`\u65AD\u5F00\u65E7\u5DE5\u7A0B\u8C03\u8BD5\u4F1A\u8BDD\u5931\u8D25\uFF1A${error}`, "error");
      return false;
    }
    stopPolling(false);
    setDebugMode(false, null);
    syncFirmwareMatchUi();
    return true;
  }
  function renderTuneCards() {
    const wrap = $("tuneCards");
    wrap.replaceChildren();
    const rules = state.whitelist.rules || [];
    if (!rules.length) {
      wrap.appendChild(el("div", { class: "meta-box muted small", text: "\u7EAF\u53EA\u8BFB\u4F1A\u8BDD\uFF08\u672A\u52A0\u8F7D\u767D\u540D\u5355\uFF09\u3002" }));
      return;
    }
    syncFirmwareMatchUi();
    const fwState = getFirmwareMatchState();
    const fwBlocked = fwState === "mismatch" || fwState === "unverified";
    const writeBlocked = Boolean(state.activeSession) && !isDebugStateKnown() || fwBlocked;
    const writeBlockedReason = fwBlocked ? "\u56FA\u4EF6\u5C1A\u672A\u5339\u914D\u6216\u672A\u9A8C\u8BC1\u8BBE\u5907\u6807\u8BC6\uFF0C\u4EC5\u5141\u8BB8\u88AB\u52A8\u89C2\u6D4B" : "\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u6682\u4E0D\u53EF\u5199\u5165";
    for (const rule of rules) {
      const wv = allWatchVars().find((w) => w.name === rule.symbol);
      const cur = wv && typeof wv.latestVal === "number" ? wv.latestVal : rule.min;
      const num = el("input", { type: "number", step: "any", min: rule.min, max: rule.max, value: String(cur) });
      const rng = el("input", { type: "range", min: rule.min, max: rule.max, step: rule.scalar_type === "f32" ? "0.01" : "1", value: String(cur) });
      rng.addEventListener("input", () => {
        num.value = rng.value;
      });
      num.addEventListener("input", () => {
        rng.value = num.value;
      });
      const writeBtn = el("button", {
        type: "button",
        class: "btn btn-xs btn-primary",
        text: "\u5199\u5165\u2026",
        title: writeBlocked ? writeBlockedReason : void 0,
        onclick: () => openTuneConfirm(rule, Number(num.value), wv)
      });
      writeBtn.disabled = writeBlocked;
      wrap.appendChild(el("div", { class: "tune-card" }, [
        el("div", { class: "section-row" }, [el("strong", { class: "mono small", text: rule.symbol }), el("span", { class: "muted small", text: `[${rule.min}, ${rule.max}]` })]),
        el("div", { class: "tune-card-row" }, [rng, num]),
        writeBtn
      ]));
    }
  }
  function openTuneConfirm(rule, newValue, wv) {
    if (!isDebugStateKnown()) {
      logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u5DF2\u7981\u6B62\u70ED\u8C03\u53C2\u5199\u5165\u3002", "error");
      return;
    }
    const fwState = getFirmwareMatchState();
    if (fwState === "mismatch" || fwState === "unverified") {
      logEvent("\u56FA\u4EF6\u5C1A\u672A\u5339\u914D\u6216\u672A\u9A8C\u8BC1\u8BBE\u5907\u6807\u8BC6\uFF0C\u4EC5\u5141\u8BB8\u88AB\u52A8\u89C2\u6D4B\uFF0C\u5DF2\u7981\u6B62\u5199\u5165\u3002", "error");
      return;
    }
    const opMode = $("tuneOpModeInput")?.value.trim() || void 0;
    state.pendingTune = {
      variable: rule.symbol,
      expect_raw_bits: wv?.rawBits ?? void 0,
      expect_value: wv && typeof wv.latestVal === "number" ? wv.latestVal : void 0,
      new_value: newValue,
      mode: rule.require_coop ? "firmware_cooperative" : "direct_ram",
      operating_mode: opMode
    };
    $("tuneDialogBody").textContent = [
      `\u53D8\u91CF:   ${rule.symbol} (${rule.scalar_type})`,
      `\u5F53\u524D\u503C: ${state.pendingTune.expect_value ?? "\u81EA\u52A8\u56DE\u8BFB"} (${wv?.rawHex || "\u2014"})`,
      `\u76EE\u6807\u503C: ${newValue}`,
      `\u6A21\u5F0F:   ${opMode || "(\u672A\u6307\u5B9A)"}`,
      `\u8303\u56F4:   [${rule.min}, ${rule.max}] \xB7 max_step=${rule.max_step}`
    ].join("\n");
    $("tuneDialog").showModal();
  }
  function addReceipt(r) {
    state.receipts.unshift(r);
    const tbody = $("receiptTableBody");
    tbody.replaceChildren();
    for (const rec of state.receipts.slice(0, 30)) {
      const shortName = rec.variable.split("::").pop() || rec.variable;
      tbody.appendChild(el("tr", {}, [
        el("td", { class: "mono", text: shortName }),
        el("td", { class: "mono", text: `${rec.old_value ?? "\u2014"}\u2192${rec.readback_value ?? "\u2014"}` }),
        el("td", { class: rec.status === "applied" ? "sev-ok" : "sev-error", text: rec.evidence })
      ]));
    }
  }
  function resolveDwarfFilePath(dwarfFile) {
    if (!dwarfFile) return null;
    const cleaned = dwarfFile.replace(/\\/g, "/");
    const norm = normalizePathKey(dwarfFile);
    const base = cleaned.split("/").pop()?.toLowerCase() || "";
    const tabMatch = state.openTabs.find((t2) => {
      const tn = normalizePathKey(t2.path);
      const tb = tn.split("\\").pop() || "";
      return tn === norm || tn.endsWith(`\\${norm}`) || base && tb === base;
    });
    if (tabMatch) return tabMatch.path;
    const files = [];
    for (const t2 of state.project?.targets || []) {
      for (const g of t2.groups || []) {
        for (const f of g.files || []) files.push(f.path || f);
      }
    }
    for (const f of state.project?.source_files || []) files.push(f.path || f);
    for (const fp of files) {
      if (typeof fp !== "string") continue;
      const fn = normalizePathKey(fp);
      const fb = fn.split("\\").pop() || "";
      if (fn === norm || fn.endsWith(`\\${norm}`) || base && fb === base) return fp;
    }
    if (/^[a-zA-Z]:[\\/]/.test(dwarfFile) || dwarfFile.startsWith("/")) return dwarfFile;
    if (state.project?.base_dir) return `${state.project.base_dir}\\${dwarfFile.replace(/\//g, "\\")}`;
    return dwarfFile;
  }
  function isPanelVisible(tabId) {
    const btn = $(tabId);
    return btn?.getAttribute("aria-selected") === "true" && document.body.dataset.panelOpen !== "false";
  }
  function parseAddressInput(raw) {
    const t2 = (raw || "").trim();
    if (!t2) return null;
    if (t2.toUpperCase() === "SP") return state.lastDebugSnapshot?.sp ?? null;
    if (t2.toUpperCase() === "PC") return state.lastDebugSnapshot?.pc ?? null;
    if (t2.toUpperCase() === "LR") return state.lastDebugSnapshot?.lr ?? null;
    if (/^0x[0-9a-f]+$/i.test(t2)) return Number.parseInt(t2, 16);
    if (/^\d+$/.test(t2)) return Number.parseInt(t2, 10);
    const sym = (state.symbolsCache || []).find((s) => s.name === t2 || s.qualified_name === t2);
    if (sym && typeof sym.address === "number") return sym.address;
    return null;
  }
  async function syncHaltedPcHighlight(frame) {
    if (!state.lastDebugSnapshot?.halted || !frame) {
      state.haltedPcLocation = null;
      syncEditorDecorations();
      return;
    }
    if (frame.file && frame.line) {
      const resolved = resolveDwarfFilePath(frame.file);
      if (resolved) {
        state.haltedPcLocation = { path: resolved, line: frame.line };
        await openEditorFile(resolved, frame.line, null, false);
        return;
      }
    }
    state.haltedPcLocation = null;
    syncEditorDecorations();
  }
  var cslCtxLocal = null;
  var cslCtxFrameIdx = null;
  var cslCtxSnap = null;
  function createSvgIcon(kind) {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", kind === "param" ? "0 0 22 14" : "0 0 14 14");
    svg.setAttribute("width", kind === "param" ? "22" : "14");
    svg.setAttribute("height", "14");
    svg.setAttribute("aria-hidden", "true");
    svg.classList.add("keil-ico");
    if (kind === "param") svg.classList.add("keil-ico-param");
    const cube = (cx, fillTop, fillLeft, fillRight) => {
      const p1 = document.createElementNS(ns, "polygon");
      p1.setAttribute("points", `${cx},2 ${cx + 4},4.5 ${cx},7 ${cx - 4},4.5`);
      p1.setAttribute("fill", fillTop);
      const p2 = document.createElementNS(ns, "polygon");
      p2.setAttribute("points", `${cx - 4},4.5 ${cx},7 ${cx},12 ${cx - 4},9.5`);
      p2.setAttribute("fill", fillLeft);
      const p3 = document.createElementNS(ns, "polygon");
      p3.setAttribute("points", `${cx + 4},4.5 ${cx},7 ${cx},12 ${cx + 4},9.5`);
      p3.setAttribute("fill", fillRight);
      svg.append(p1, p2, p3);
    };
    if (kind === "fn") {
      cube(7, "#c4b5fd", "#7c6fa0", "#5b507a");
    } else if (kind === "auto") {
      cube(7, "#93c5fd", "#3b82f6", "#1d4ed8");
    } else {
      const arr = document.createElementNS(ns, "polygon");
      arr.setAttribute("points", "1,5 6,5 6,3 10,7 6,11 6,9 1,9");
      arr.setAttribute("fill", "#d946ef");
      svg.appendChild(arr);
      cube(15, "#93c5fd", "#3b82f6", "#1d4ed8");
    }
    return svg;
  }
  function formatLocalDisplayValue(lv) {
    const rawVal = String(lv.value ?? "");
    if (rawVal === "<not in scope>" || rawVal === "<optimized out>") return rawVal;
    const t2 = String(lv.type_name || "").toLowerCase();
    const isChar = t2.includes("char") || t2 === "uint8_t" || t2 === "int8_t" || t2 === "u8" || t2 === "i8";
    if (isChar && lv.raw_hex) {
      const byte = Number.parseInt(lv.raw_hex, 16) & 255;
      const ch = byte === 0 ? "\\0" : byte === 10 ? "\\n" : byte === 13 ? "\\r" : byte === 9 ? "\\t" : byte >= 32 && byte <= 126 ? String.fromCharCode(byte) : ".";
      const numStr = state.hexDisplay ? `0x${byte.toString(16).toUpperCase().padStart(2, "0")}` : String(byte);
      return `${numStr} '${ch}'`;
    }
    if (state.hexDisplay && lv.raw_hex) return lv.raw_hex.replace(/^0x/, "0x");
    return rawVal;
  }
  function formatLocalType(lv) {
    return lv.is_param ? `param - ${lv.type_name}` : `auto - ${lv.type_name}`;
  }
  var periodicDebugInFlight = false;
  var periodicDebugFailures = 0;
  function syncPeriodicDebugTimer() {
    if (state.periodicDebugTimer) {
      clearInterval(state.periodicDebugTimer);
      state.periodicDebugTimer = null;
    }
    const hasArmedBreakpoints = (state.boundBreakpoints?.length ?? 0) > 0 || state.sourceBreakpoints.size > 0 || (state.breakpointConfigs || []).some((c) => c.enabled);
    const hasAdvancedBp = (state.boundBreakpoints || []).some(
      (b) => b.enabled !== false && (b.kind === "watchpoint" || Boolean(b.condition) || (b.hit_count_target || 1) > 1)
    );
    const alreadyHalted = state.lastDebugSnapshot?.halted === true;
    if (!state.activeSession || !state.periodicWindowUpdate && (!hasArmedBreakpoints || alreadyHalted)) {
      return;
    }
    const intervalMs = hasAdvancedBp ? 100 : state.periodicWindowUpdate ? 500 : 350;
    state.periodicDebugTimer = window.setInterval(async () => {
      if (!state.activeSession || periodicDebugInFlight) return;
      const armed = (state.boundBreakpoints?.length ?? 0) > 0 || state.sourceBreakpoints.size > 0 || (state.breakpointConfigs || []).some((c) => c.enabled);
      const haltedNow = state.lastDebugSnapshot?.halted === true;
      if (!state.periodicWindowUpdate && (!armed || haltedNow)) return;
      periodicDebugInFlight = true;
      try {
        const sidQs = state.activeSession?.session_id ? `?session_id=${encodeURIComponent(state.activeSession.session_id)}` : "";
        const { json } = await api(`/api/debug/state${sidQs}`);
        if (!json.ok || !json.data) {
          periodicDebugFailures += 1;
          if (periodicDebugFailures >= 3) updateRunControls();
          return;
        }
        periodicDebugFailures = 0;
        const cur = state.lastDebugSnapshot;
        const next = json.data;
        const hasLogs = Array.isArray(next.breakpoint_logs) && next.breakpoint_logs.length > 0;
        const changed = !cur || cur.halted !== next.halted || cur.pc !== next.pc || cur.halt_call_count !== next.halt_call_count || hasLogs;
        if (changed) renderDebugSnapshot(next);
      } catch {
        periodicDebugFailures += 1;
        if (periodicDebugFailures >= 3) updateRunControls();
      } finally {
        periodicDebugInFlight = false;
      }
    }, intervalMs);
  }
  function renderCallStackLocals(snap) {
    const csBody = $("callStackBody");
    if (!csBody) return;
    csBody.replaceChildren();
    if (!snap || !snap.halted) {
      csBody.appendChild(el("tr", {}, [
        el("td", {
          class: "muted small",
          colspan: "3",
          text: "<target running \u2014 click Halt to view Call Stack + Locals>"
        })
      ]));
      return;
    }
    const frames = snap.call_stack || [];
    if (!frames.length) {
      csBody.appendChild(el("tr", {}, [
        el("td", { class: "muted small", colspan: "3", text: "<no stack frames>" })
      ]));
      return;
    }
    const openMenuAt = (e, mode, frameIdx, lv) => {
      e.preventDefault();
      e.stopPropagation();
      const menu = $("cslContextMenu");
      if (!menu) return;
      cslCtxSnap = snap;
      cslCtxFrameIdx = frameIdx;
      cslCtxLocal = lv;
      const fg = $("cslCtxFrameGroup");
      const lg = $("cslCtxLocalGroup");
      if (fg) fg.hidden = mode !== "frame";
      if (lg) lg.hidden = mode !== "local";
      if (mode === "frame" && frameIdx !== null) {
        const callerBtn = $("cslCtxCallerBtn");
        if (callerBtn) callerBtn.disabled = frameIdx + 1 >= frames.length;
      }
      if (mode === "local" && lv) {
        const memBtn = $("cslCtxMemoryBtn");
        if (memBtn) memBtn.disabled = lv.address === null || lv.address === void 0;
      }
      const hexChk = $("cslCtxHexCheck");
      if (hexChk) hexChk.textContent = state.hexDisplay ? "\u2713" : "";
      menu.style.left = `${Math.max(4, Math.min(e.clientX, window.innerWidth - 220))}px`;
      menu.style.top = `${Math.max(4, Math.min(e.clientY, window.innerHeight - 180))}px`;
      try {
        menu.showPopover();
      } catch {
      }
    };
    frames.forEach((f, idx) => {
      const locals = f.locals || [];
      const hasLocals = locals.length > 0;
      const isExpanded = state.expandedFrames.has(idx);
      const fnLabel = f.symbol ? f.offset ? `${f.symbol}+0x${f.offset.toString(16)}` : f.symbol : "<unknown>";
      const locSuffix = f.file && f.line ? ` (${f.file.split(/[\\/]/).pop()}:${f.line})` : "";
      const pcHex = `0x${(f.pc || 0).toString(16).toUpperCase().padStart(8, "0")}`;
      const sigText = f.signature || "void f()";
      const toggleEl = hasLocals ? el("button", {
        type: "button",
        class: "keil-tree-toggle",
        text: isExpanded ? "\u2212" : "+",
        "aria-expanded": isExpanded ? "true" : "false",
        "aria-label": `${isExpanded ? "\u6298\u53E0" : "\u5C55\u5F00"} ${fnLabel} \u5C40\u90E8\u53D8\u91CF`,
        onclick: (e) => {
          e.stopPropagation();
          if (state.expandedFrames.has(idx)) state.expandedFrames.delete(idx);
          else state.expandedFrames.add(idx);
          renderCallStackLocals(snap);
        }
      }) : el("span", { class: "keil-tree-spacer", "aria-hidden": "true" });
      const frameRowClass = [
        "keil-csl-frame",
        idx === 0 ? "active-frame" : "",
        idx === state.selectedFrameIndex ? "selected" : ""
      ].filter(Boolean).join(" ");
      const tr = el("tr", {
        class: frameRowClass,
        title: `${fnLabel} @ ${pcHex}${locSuffix}`,
        onclick: async () => {
          state.selectedFrameIndex = idx;
          csBody.querySelectorAll("tr.keil-csl-frame").forEach((r, ri) => {
            r.classList.toggle("selected", ri === idx);
          });
          await syncHaltedPcHighlight(f);
          if (isPanelVisible("btab-disasm")) await refreshDisassembly(f.pc);
        },
        ondblclick: () => {
          if (!hasLocals) return;
          if (state.expandedFrames.has(idx)) state.expandedFrames.delete(idx);
          else state.expandedFrames.add(idx);
          renderCallStackLocals(snap);
        },
        oncontextmenu: (e) => openMenuAt(e, "frame", idx, null)
      }, [
        el("td", {}, [
          el("div", { class: "keil-tree-cell" }, [
            toggleEl,
            createSvgIcon("fn"),
            el("span", { class: "keil-tree-label mono keil-name-highlight", text: fnLabel })
          ])
        ]),
        el("td", {
          class: "mono small",
          text: pcHex,
          title: `${pcHex}${locSuffix}`
        }),
        el("td", { class: "muted small mono", text: sigText, title: sigText })
      ]);
      csBody.appendChild(tr);
      if (isExpanded && hasLocals) {
        locals.forEach((lv, lIdx) => {
          const isLast = lIdx === locals.length - 1;
          const valStr = formatLocalDisplayValue(lv);
          const isMutedVal = valStr === "<not in scope>" || valStr === "<optimized out>";
          csBody.appendChild(el("tr", {
            class: "keil-csl-local",
            oncontextmenu: (e) => openMenuAt(e, "local", idx, lv)
          }, [
            el("td", { title: `${lv.name} (${lv.location})` }, [
              el("div", { class: "keil-tree-cell" }, [
                el("span", { class: "keil-tree-branch", text: isLast ? "\u2514" : "\u251C", "aria-hidden": "true" }),
                createSvgIcon(lv.is_param ? "param" : "auto"),
                el("span", { class: "keil-tree-label mono", text: lv.name })
              ])
            ]),
            el("td", {
              class: isMutedVal ? "mono small keil-opt-out" : "mono small",
              text: valStr,
              title: lv.raw_hex ? `${lv.value} (${lv.raw_hex})` : String(valStr)
            }),
            el("td", {
              class: "muted small mono",
              text: formatLocalType(lv),
              title: lv.location || lv.type_name
            })
          ]));
        });
      }
    });
  }
  var skipLiveImpactPromptForSession = false;
  var lastKnownState = null;
  function resetLiveImpactPromptState() {
    skipLiveImpactPromptForSession = false;
    lastKnownState = null;
    lastPollQuality = "valid";
    memAddrUserEdited = false;
  }
  function isDebugStateKnown() {
    return Boolean(
      state.activeSession && state.lastDebugSnapshot && typeof state.lastDebugSnapshot.halted === "boolean"
    );
  }
  function isLiveModeRunning() {
    if (!state.activeSession || state.lastDebugSnapshot?.halted === true) return false;
    return state.debugStartMode === "live" || state.activeSession?.state === "live_read_only" || state.activeSession?.state === "live_tune_authorized";
  }
  function confirmLiveImpact(kind) {
    if (!isLiveModeRunning() || skipLiveImpactPromptForSession) return Promise.resolve(true);
    const dialog = $("liveImpactDialog");
    const titleEl = $("live-impact-title");
    const bodyEl = $("liveImpactBody");
    const confirmBtn = $("liveImpactConfirmBtn");
    const skipChk = $("liveImpactSkipChk");
    if (!dialog || !titleEl || !bodyEl || !confirmBtn) return Promise.resolve(true);
    if (kind === "halt") {
      titleEl.textContent = "\u786E\u8BA4\u5728 Live \u6A21\u5F0F\u4E0B\u6682\u505C MCU\uFF1F";
      confirmBtn.textContent = "\u786E\u8BA4\u6682\u505C\u6838\u5FC3";
      bodyEl.textContent = [
        "\u5F53\u524D\u5904\u4E8E\u975E\u4FB5\u5165\u5F0F Live \u8FD0\u884C\u6001\uFF0C\u6682\u505C\u6838\u5FC3\u5C06\u4EA7\u751F\u4EE5\u4E0B\u5F71\u54CD\uFF1A",
        "1. CPU \u6267\u884C\u7ACB\u5373\u505C\u6B62\uFF0C\u5B9E\u65F6\u63A7\u5236\u73AF/PWM/\u5916\u8BBE\u4E2D\u65AD\u5FAA\u73AF\u4F1A\u505C\u987F\u3002",
        "2. \u82E5\u56FA\u4EF6\u542F\u7528\u4E86\u770B\u95E8\u72D7\uFF0C\u957F\u65F6\u95F4\u505C\u6838\u53EF\u80FD\u89E6\u53D1\u770B\u95E8\u72D7\u590D\u4F4D\u3002",
        "3. \u4F1A\u8BDD\u5C06\u5207\u6362\u4E3A\u505C\u6838\u8C03\u8BD5\uFF08halt_count +1\uFF09\uFF0C\u9700\u624B\u52A8\u70B9\u51FB\u201C\u7EE7\u7EED\u201D\u6062\u590D\u8FD0\u884C\u3002"
      ].join("\n");
    } else {
      const isHalt = kind === "reset_halt";
      titleEl.textContent = "\u786E\u8BA4\u5728 Live \u6A21\u5F0F\u4E0B\u590D\u4F4D MCU\uFF1F";
      confirmBtn.textContent = isHalt ? "\u786E\u8BA4\u590D\u4F4D\u5E76\u505C\u6838" : "\u786E\u8BA4\u590D\u4F4D\u5E76\u8FD0\u884C";
      bodyEl.textContent = [
        "\u5F53\u524D\u5904\u4E8E\u975E\u4FB5\u5165\u5F0F Live \u8FD0\u884C\u6001\uFF0C\u590D\u4F4D MCU \u5C06\u4EA7\u751F\u4EE5\u4E0B\u5F71\u54CD\uFF1A",
        "1. \u6B63\u5728\u8FD0\u884C\u7684\u56FA\u4EF6\u5C06\u7ACB\u5373\u91CD\u542F\uFF0CRAM \u8FD0\u884C\u72B6\u6001\u4E0E\u5916\u8BBE\u5BC4\u5B58\u5668\u5C06\u88AB\u91CD\u7F6E\u3002",
        "2. \u5F53\u524D\u70ED\u8C03\u53C2\u6388\u6743\uFF08live_tune_authorized\uFF09\u53CA\u672A\u6D88\u8D39\u6388\u6743\u5C06\u88AB\u7ACB\u5373\u540A\u9500\u3002",
        "3. \u82E5\u8BBE\u5907\u8FDE\u63A5\u7535\u673A\u6216\u6267\u884C\u673A\u6784\uFF0C\u8BF7\u5148\u786E\u8BA4\u590D\u4F4D\u4E0D\u4F1A\u9020\u6210\u673A\u68B0\u6216\u7535\u6C14\u98CE\u9669\u3002",
        isHalt ? "4. \u590D\u4F4D\u540E\u6838\u5FC3\u4FDD\u6301\u505C\u673A\u72B6\u6001\uFF0C\u5DE5\u5177\u5C06\u5C1D\u8BD5\u6062\u590D\u786C\u4EF6\u65AD\u70B9\u3002" : "4. \u590D\u4F4D\u540E\u6838\u5FC3\u5C06\u7EE7\u7EED\u8FD0\u884C\uFF0C\u5DE5\u5177\u5C06\u5C1D\u8BD5\u6062\u590D\u786C\u4EF6\u65AD\u70B9\u3002"
      ].join("\n");
    }
    if (skipChk) skipChk.checked = false;
    dialog.returnValue = "";
    return new Promise((resolve) => {
      dialog.addEventListener("close", () => {
        const val = dialog.returnValue;
        dialog.returnValue = "";
        const accepted = val === "confirm";
        if (accepted && skipChk?.checked) {
          skipLiveImpactPromptForSession = true;
        }
        resolve(accepted);
      }, { once: true });
      dialog.showModal();
    });
  }
  function reportDebugWarnings(warnings) {
    if (!Array.isArray(warnings) || !warnings.length) return 0;
    openOutputPanel();
    for (const w of warnings) {
      const msg = String(w);
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** WARNING: ${msg} ***`);
    }
    return warnings.length;
  }
  function updateRunControls(halted) {
    const haltBtn = $("dbgHaltBtn");
    const tbResetBtn = $("dbgToolbarResetBtn");
    const resetBtn = $("dbgResetBtn");
    const liveRunning = Boolean(state.activeSession) && halted === false && (state.debugStartMode === "live" || state.activeSession?.state === "live_read_only" || state.activeSession?.state === "live_tune_authorized");
    if (haltBtn) {
      haltBtn.disabled = halted !== false;
      haltBtn.title = liveRunning ? "\u6682\u505C\u6267\u884C\u5E76\u505C\u6838 (F6) \u2014 Live \u6A21\u5F0F\u4E0B\u4F1A\u4E2D\u65AD\u63A7\u5236\u5FAA\u73AF\u5E76\u5207\u6362\u4E3A\u505C\u6838\u8C03\u8BD5" : "\u6682\u505C\u6267\u884C\u5E76\u505C\u6838\uFF0C\u4FDD\u6301\u8C03\u8BD5\u8FDE\u63A5 (F6)";
    }
    if (tbResetBtn) {
      tbResetBtn.title = liveRunning ? "\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5) \u2014 Live \u6A21\u5F0F\u4E0B\u4F1A\u91CD\u542F MCU \u5E76\u540A\u9500\u70ED\u8C03\u53C2\u6388\u6743" : "\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5)";
    }
    if (resetBtn) {
      resetBtn.title = liveRunning ? "\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5) \u2014 Live \u6A21\u5F0F\u4E0B\u4F1A\u91CD\u542F MCU \u5E76\u540A\u9500\u70ED\u8C03\u53C2\u6388\u6743" : "\u590D\u4F4D\u5E76\u505C\u6838 (Ctrl+Shift+F5)";
    }
    for (const id of ["dbgContinueBtn", "dbgStepInBtn", "dbgStepOverBtn", "dbgStepOutBtn", "dbgStepBtn"]) {
      $(id).disabled = halted !== true;
    }
    const rtcBtn = $("dbgRunToCursorBtn");
    if (rtcBtn) rtcBtn.disabled = halted === void 0 || !state.activeSession;
    $("modeBadge").textContent = halted === void 0 ? "UNKNOWN" : halted ? "HALTED" : "LIVE";
    if (halted === void 0) {
      state.lastDebugSnapshot = null;
      $("dbgModeBadge").textContent = "\u72B6\u6001\u672A\u77E5";
    }
    const knownNow = halted !== void 0;
    if (knownNow !== lastKnownState) {
      lastKnownState = knownNow;
      renderWatchTables();
      renderTuneCards();
    }
  }
  function renderDebugSnapshot(snap) {
    if (!snap) return;
    state.lastDebugSnapshot = snap;
    updateRunControls(snap.halted);
    state.boundBreakpoints = snap.breakpoint_details || [];
    state.selectedFrameIndex = 0;
    const frames = snap.call_stack || [];
    const nextExpanded = /* @__PURE__ */ new Set();
    for (const idx of state.expandedFrames) {
      if (idx < frames.length) nextExpanded.add(idx);
    }
    if (frames.length > 0) nextExpanded.add(0);
    state.expandedFrames = nextExpanded;
    $("dbgModeBadge").textContent = snap.halted ? `HALTED${snap.pc != null ? ` @ 0x${snap.pc.toString(16).padStart(8, "0")}` : ""} (cnt=${snap.halt_call_count})` : `LIVE (halt=${snap.halt_call_count})`;
    if (!state.isBuilding && $("buildOutputStatus")) {
      $("buildOutputStatus").textContent = snap.halted ? "Debug halted" : "Debug live";
    }
    $("haltStatus").textContent = `Halt: ${snap.halt_call_count}`;
    if (Array.isArray(snap.breakpoint_logs) && snap.breakpoint_logs.length) {
      for (const line of snap.breakpoint_logs) {
        appendOutputLine(`[${tsNow()}] ${line}`);
        logEvent(line, "info");
      }
    }
    if (snap.stop_reason === "watchpoint" || snap.stop_reason === "conditional_breakpoint") {
      logEvent(`Stopped by ${snap.stop_reason}${snap.pc != null ? ` @ 0x${snap.pc.toString(16).padStart(8, "0")}` : ""}`, "info");
    }
    renderCallStackLocals(snap);
    renderBreakpointsList(snap.breakpoints || [], snap.breakpoint_details || []);
    window.__mcuOnBreakpointsUpdated?.();
    syncPeriodicDebugTimer();
    const regsGrid = $("coreRegsGrid");
    regsGrid.replaceChildren();
    if (snap.registers) {
      const regEntries = [
        ["PC", snap.registers.pc],
        ["LR", snap.registers.lr],
        ["SP", snap.registers.sp],
        ["xPSR", snap.registers.xpsr],
        ...(snap.registers.r || []).map((v, i) => [`R${i}`, v])
      ];
      const nextMap = {};
      for (const [k, v] of regEntries) {
        const u = v >>> 0;
        nextMap[k] = u;
        const changed = state.prevRegisters !== null && state.prevRegisters[k] !== u;
        regsGrid.appendChild(el("div", {
          class: changed ? "reg-changed" : "",
          text: `${k}: 0x${u.toString(16).padStart(8, "0")}`
        }));
      }
      state.prevRegisters = nextMap;
    } else {
      state.prevRegisters = null;
      regsGrid.appendChild(el("div", { class: "muted", text: "\u8FD0\u884C\u4E2D\uFF08\u70B9\u51FB Halt \u8BFB\u53D6\u5BC4\u5B58\u5668\uFF09" }));
    }
    if (snap.halted) {
      syncHaltedPcHighlight(frames[0]);
    } else {
      state.haltedPcLocation = null;
      syncEditorDecorations();
    }
    if (isPanelVisible("btab-disasm")) refreshDisassembly();
    if (isPanelVisible("btab-memory")) refreshMemoryDump();
  }
  async function refreshDisassembly(addrOverride) {
    if (!state.activeSession) return;
    const body = $("disasmBody");
    if (!body) return;
    const raw = $("disasmAddrInput")?.value.trim() || "";
    const parsedAddr = addrOverride !== void 0 && addrOverride !== null ? addrOverride : parseAddressInput(raw);
    const sidParam = state.activeSession?.session_id ? `&session_id=${encodeURIComponent(state.activeSession.session_id)}` : "";
    const qs = (parsedAddr !== null ? `?address=0x${parsedAddr.toString(16)}&count=48` : "?count=48") + sidParam;
    const { json } = await api(`/api/debug/disasm${qs}`);
    if (!json.ok) {
      $("disasmStatusLabel").textContent = json.error?.message || "\u8BFB\u53D6\u5931\u8D25";
      return;
    }
    const { base_address, pc, instructions } = json.data;
    $("disasmStatusLabel").textContent = `0x${(base_address || 0).toString(16).padStart(8, "0")} \xB7 ${(instructions || []).length} \u6761`;
    const bpSet = new Set(state.lastDebugSnapshot?.breakpoints || []);
    body.replaceChildren();
    for (const ins of instructions || []) {
      const isPc = pc != null && ins.address === pc;
      const hasBp = bpSet.has(ins.address);
      const srcParts = [];
      if (ins.symbol) srcParts.push(`<${ins.symbol}>`);
      if (ins.file && ins.line) srcParts.push(`${ins.file.split(/[\\/]/).pop()}:${ins.line}`);
      const bpBtn = el("button", {
        type: "button",
        class: hasBp ? "disasm-bp-btn active" : "disasm-bp-btn",
        text: hasBp ? "\u25CF" : "\u25CB",
        title: hasBp ? "\u6E05\u9664\u65AD\u70B9" : "\u8BBE\u7F6E\u65AD\u70B9",
        onclick: async () => {
          const { json: bpRes } = await api("/api/debug/breakpoint", {
            method: "POST",
            body: JSON.stringify({
              session_id: state.activeSession?.session_id,
              action: hasBp ? "clear" : "set",
              address: ins.address
            })
          });
          if (bpRes.ok) renderDebugSnapshot(bpRes.data);
        }
      });
      body.appendChild(el("tr", { class: isPc ? "disasm-pc-row" : "" }, [
        el("td", {}, [bpBtn]),
        el("td", { text: `${isPc ? "\u25B6 " : ""}0x${ins.address.toString(16).padStart(8, "0")}` }),
        el("td", { class: "muted", text: ins.bytes_hex }),
        el("td", { text: `${ins.mnemonic}${ins.operands ? ` ${ins.operands}` : ""}` }),
        el("td", { class: "disasm-src-hint small", text: srcParts.join(" ") })
      ]));
    }
  }
  function resolveDefaultMemoryAddress() {
    if (typeof state.lastDebugSnapshot?.sp === "number" && state.lastDebugSnapshot.sp > 0) {
      return state.lastDebugSnapshot.sp >>> 0 & ~15;
    }
    const watchRam = allWatchVars().find((w) => typeof w.address === "number" && w.address >= 536870912 && w.address < 1073741824);
    if (watchRam && typeof watchRam.address === "number") {
      return watchRam.address >>> 0 & ~15;
    }
    const symRam = (state.symbolsCache || []).find((s) => typeof s.address === "number" && s.address >= 536870912 && s.address < 1073741824);
    if (symRam && typeof symRam.address === "number") {
      return symRam.address >>> 0 & ~15;
    }
    return 536870912;
  }
  async function refreshMemoryDump(addrOverride) {
    if (!state.activeSession) return;
    const body = $("memDumpBody");
    if (!body) return;
    const inp = $("memAddrInput");
    let addr;
    if (addrOverride !== void 0 && addrOverride !== null) {
      addr = addrOverride;
    } else if (!memAddrUserEdited) {
      addr = resolveDefaultMemoryAddress();
      if (inp) inp.value = `0x${addr.toString(16).padStart(8, "0")}`;
    } else {
      const raw = inp?.value.trim() || "";
      addr = parseAddressInput(raw) ?? resolveDefaultMemoryAddress();
    }
    const length = Number($("memLenSelect")?.value) || 256;
    const width = Number($("memWidthSelect")?.value) || 8;
    const sidParam = state.activeSession?.session_id ? `&session_id=${encodeURIComponent(state.activeSession.session_id)}` : "";
    const { json } = await api(`/api/debug/memory?address=0x${addr.toString(16)}&length=${length}${sidParam}`);
    if (!json.ok) {
      $("memRegionBadge").textContent = json.error?.message || "\u8BFB\u53D6\u5931\u8D25";
      return;
    }
    const data = json.data;
    const bytes = data.bytes || [];
    $("memRegionBadge").textContent = `${data.region_name || data.region_kind || "unknown"} \xB7 ${bytes.length} B`;
    const prev = state.prevMemoryDump && state.prevMemoryDump.address === data.address ? state.prevMemoryDump.bytes : null;
    body.replaceChildren();
    for (let off = 0; off < bytes.length; off += 16) {
      const rowAddr = data.address + off;
      const hexCell = el("td", { class: "mem-hex-cell" });
      const asciiChars = [];
      const chunk = bytes.slice(off, off + 16);
      if (width === 32) {
        for (let i = 0; i < chunk.length; i += 4) {
          const b0 = chunk[i] ?? 0;
          const b1 = chunk[i + 1] ?? 0;
          const b2 = chunk[i + 2] ?? 0;
          const b3 = chunk[i + 3] ?? 0;
          const word = (b3 << 24 | b2 << 16 | b1 << 8 | b0) >>> 0;
          const changed = prev !== null && [0, 1, 2, 3].some((k) => prev[off + i + k] !== bytes[off + i + k]);
          hexCell.appendChild(el("span", {
            class: changed ? "mem-changed" : "",
            text: `${word.toString(16).padStart(8, "0")} `
          }));
        }
      } else if (width === 16) {
        for (let i = 0; i < chunk.length; i += 2) {
          const b0 = chunk[i] ?? 0;
          const b1 = chunk[i + 1] ?? 0;
          const hw = (b1 << 8 | b0) & 65535;
          const changed = prev !== null && (prev[off + i] !== bytes[off + i] || prev[off + i + 1] !== bytes[off + i + 1]);
          hexCell.appendChild(el("span", {
            class: changed ? "mem-changed" : "",
            text: `${hw.toString(16).padStart(4, "0")} `
          }));
        }
      } else {
        for (let i = 0; i < chunk.length; i++) {
          const changed = prev !== null && prev[off + i] !== chunk[i];
          hexCell.appendChild(el("span", {
            class: changed ? "mem-changed" : "",
            text: `${chunk[i].toString(16).padStart(2, "0")}${i === 7 ? "  " : " "}`
          }));
        }
      }
      for (const b of chunk) asciiChars.push(b >= 32 && b <= 126 ? String.fromCharCode(b) : ".");
      body.appendChild(el("tr", {}, [
        el("td", { class: "muted", text: `0x${rowAddr.toString(16).padStart(8, "0")}` }),
        hexCell,
        el("td", { class: "mem-ascii-cell", text: asciiChars.join("") })
      ]));
    }
    state.prevMemoryDump = { address: data.address, bytes };
  }
  function watchSymbol(name) {
    return state.symbolsCache.find((s) => s.qualified_name === name || s.name === name) ?? { name, address: null, scalar_type: "?" };
  }
  async function addSelectedVarToWatch(channel) {
    if (!state.activeSession) return;
    const expr = getSelectedVariableExpression();
    if (!expr) {
      logEvent("\u8BF7\u5148\u9009\u4E2D\u5355\u4E2A\u53D8\u91CF\u540D\u518D\u6DFB\u52A0\u5230 Watch \u901A\u9053\u3002", "error");
      return;
    }
    const sym = await resolveSymbolFromElf(expr) ?? watchSymbol(expr);
    if (channel === "both") {
      addWatch(1, sym);
      addWatch(2, sym);
      logEvent(`Added '${sym.name}' to Watch 1 & Watch 2`, "ok");
    } else {
      addWatch(channel, sym);
      logEvent(`Added '${sym.name}' to Watch ${channel}`, "ok");
    }
    pollOnce();
  }
  var debugActionInFlight = false;
  async function runDebugAction(action) {
    if (!state.activeSession) {
      logEvent("\u8BF7\u5148\u542F\u52A8\u8C03\u8BD5\u4F1A\u8BDD (Ctrl+F5)\u3002", "info");
      return;
    }
    if (!isDebugStateKnown()) {
      logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF08\u63A2\u9488\u8BFB\u53D6\u5931\u8D25\u6216\u672A\u5C31\u7EEA\uFF09\uFF0C\u5DF2\u7981\u6B62\u6267\u884C\u505C\u6838/\u5355\u6B65\u63A7\u5236\uFF0C\u8BF7\u5148\u5237\u65B0\u72B6\u6001\u3001\u590D\u4F4D\u6216\u91CD\u8FDE\u3002", "error");
      return;
    }
    if (action === "halt") {
      if (state.lastDebugSnapshot?.halted === true) return;
      if (!await confirmLiveImpact("halt")) return;
    } else if (state.lastDebugSnapshot?.halted === false) {
      logEvent("\u76EE\u6807\u6B63\u5728\u8FD0\u884C\uFF0C\u8BF7\u5148\u6682\u505C (F6) \u6216\u7B49\u5F85\u547D\u4E2D\u65AD\u70B9\u540E\u518D\u5355\u6B65\u8C03\u8BD5\u3002", "info");
      return;
    }
    if (debugActionInFlight) return;
    const endpointMap = {
      halt: { url: "/api/debug/halt", payload: {} },
      continue: { url: "/api/debug/continue", payload: {} },
      step_over: { url: "/api/debug/step_over", payload: {} },
      step_in: { url: "/api/debug/step_in", payload: { source_level: true } },
      step_out: { url: "/api/debug/step_out", payload: {} },
      step: { url: "/api/debug/step", payload: {} }
    };
    debugActionInFlight = true;
    try {
      const spec = endpointMap[action];
      const { json } = await api(spec.url, {
        method: "POST",
        body: JSON.stringify({ ...spec.payload, session_id: state.activeSession?.session_id })
      });
      if (json.ok) {
        renderDebugSnapshot(json.data);
        reportDebugWarnings(json.data?.warnings);
        if ((action === "step_over" || action === "step_out") && json.data?.halted === false) {
          logEvent("\u5355\u6B65\u7B49\u5F85\u8D85\u65F6\uFF0C\u76EE\u6807\u4ECD\u5728\u8FD0\u884C\uFF08\u53EF\u6309 F6 \u6682\u505C\uFF09\u3002", "info");
        }
      } else {
        const msg = `Debug action failed (${action}): ${json.error?.code || ""} ${json.error?.message || "error"}`;
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
      }
    } finally {
      debugActionInFlight = false;
    }
  }
  async function runToCursorLine() {
    if (!state.activeSession) {
      logEvent("\u8BF7\u5148\u542F\u52A8\u8C03\u8BD5\u4F1A\u8BDD (Ctrl+F5)\u3002", "info");
      return;
    }
    if (!isDebugStateKnown()) {
      logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF08\u63A2\u9488\u8BFB\u53D6\u5931\u8D25\u6216\u672A\u5C31\u7EEA\uFF09\uFF0C\u5DF2\u7981\u6B62\u6267\u884C\u505C\u6838/\u5355\u6B65\u63A7\u5236\uFF0C\u8BF7\u5148\u5237\u65B0\u72B6\u6001\u3001\u590D\u4F4D\u6216\u91CD\u8FDE\u3002", "error");
      return;
    }
    if (debugActionInFlight) return;
    const ed = getMonacoEditor();
    const pos = ed?.getPosition();
    const file = state.activeTabPath;
    const line = pos?.lineNumber;
    if (!file || !line) {
      logEvent("\u8BF7\u5148\u5728\u7F16\u8F91\u5668\u4E2D\u6253\u5F00\u6E90\u7801\u6587\u4EF6\u5E76\u5C06\u5149\u6807\u5B9A\u4F4D\u5230\u76EE\u6807\u884C\u3002", "info");
      return;
    }
    debugActionInFlight = true;
    try {
      const { json } = await api("/api/debug/run_to_line", {
        method: "POST",
        body: JSON.stringify({ session_id: state.activeSession?.session_id, file, line })
      });
      if (json.ok) {
        renderDebugSnapshot(json.data);
        reportDebugWarnings(json.data?.warnings);
        if (json.data?.halted === false) {
          logEvent("\u8FD0\u884C\u5230\u5149\u6807\u884C\u7B49\u5F85\u8D85\u65F6\uFF0C\u76EE\u6807\u4ECD\u5728\u8FD0\u884C\uFF08\u53EF\u6309 F6 \u6682\u505C\uFF09\u3002", "info");
        }
      } else {
        const msg = `Run to Cursor failed: ${json.error?.code || ""} ${json.error?.message || "error"}`;
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
      }
    } finally {
      debugActionInFlight = false;
    }
  }
  async function debugReset(halt = true) {
    if (!state.activeSession) return;
    if (!await confirmLiveImpact(halt ? "reset_halt" : "reset_run")) return;
    const { json } = await api("/api/debug/reset", {
      method: "POST",
      body: JSON.stringify({ session_id: state.activeSession?.session_id, halt })
    });
    if (json.ok) {
      renderDebugSnapshot(json.data);
      const warnCount = reportDebugWarnings(json.data?.warnings);
      await refreshLiveStatus();
      if (!state.lastDebugSnapshot) {
        const msg = "Target MCU reset issued, but post-reset state read failed";
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
        return;
      }
      const haltedAfter = state.lastDebugSnapshot.halted;
      const pc = state.lastDebugSnapshot.pc ?? json.data?.pc;
      const pcHex = pc != null ? ` @ 0x${pc.toString(16).toUpperCase().padStart(8, "0")}` : "";
      const level = warnCount > 0 ? "error" : "ok";
      const suffix = warnCount > 0 ? ` (${warnCount} warning(s))` : "";
      logEvent(
        haltedAfter ? `Target MCU reset (halted${pcHex})${suffix}` : `Target MCU reset & running${suffix}`,
        level
      );
    } else {
      updateRunControls();
      const msg = `Reset failed: ${json.error?.code || ""} ${json.error?.message || "error"}`;
      logEvent(msg, "error");
      appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
    }
  }
  async function syncSourceBreakpointsToTarget() {
    if (!state.activeSession) return;
    let lastSnap = null;
    let boundCount = 0;
    for (const [key, set] of Array.from(state.sourceBreakpoints.entries())) {
      const openTab = state.openTabs.find((t2) => normalizePathKey(t2.path) === key);
      const filePath = openTab?.path || key;
      const baseName = (filePath.split(/[\\/]/).pop() || filePath).toLowerCase();
      for (const ln of Array.from(set)) {
        const cfg = getSavedConfigForSource(filePath, ln);
        const { json } = await api("/api/debug/breakpoint", {
          method: "POST",
          body: JSON.stringify({
            session_id: state.activeSession?.session_id,
            action: "set",
            file: filePath,
            line: ln,
            condition: cfg?.condition || void 0,
            hit_count_target: cfg?.hit_count_target || void 0,
            command: cfg?.command || void 0,
            enabled: cfg ? cfg.enabled : true
          })
        });
        if (json.ok) {
          lastSnap = json.data;
          boundCount += 1;
          const details = json.data?.breakpoint_details || [];
          const snapped = details.find((b) => {
            const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
            return bf === baseName && b.requested_line === ln && b.line && b.line !== ln;
          });
          if (snapped) {
            const s = state.sourceBreakpoints.get(key);
            if (s) {
              s.delete(ln);
              s.add(snapped.line);
            }
            logEvent(`BP snapped from line ${ln} \u2192 ${snapped.line} (0x${snapped.address.toString(16).padStart(8, "0")})`, "info");
          } else {
            const bound = details.find((b) => {
              const bf = (b.file || "").replace(/\\/g, "/").split("/").pop()?.toLowerCase() || "";
              return bf === baseName && (b.line === ln || b.requested_line === ln);
            });
            if (bound) {
              logEvent(`BP bound: ${baseName}:${bound.line ?? ln} @ 0x${bound.address.toString(16).padStart(8, "0")}`, "ok");
            }
          }
        } else {
          logEvent(`Sync BP ${filePath}:${ln} failed: ${json.error?.message || "no line mapping"}`, "error");
        }
      }
    }
    for (const cfg of state.breakpointConfigs || []) {
      if (cfg.kind !== "watchpoint") continue;
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession?.session_id,
          action: "set",
          kind: "watchpoint",
          expression: cfg.expression,
          condition: cfg.condition || void 0,
          hit_count_target: cfg.hit_count_target || void 0,
          command: cfg.command || void 0,
          access: cfg.access || "write",
          size: cfg.size || 1,
          size_unit: cfg.size_unit || "bytes",
          enabled: cfg.enabled
        })
      });
      if (json.ok) {
        lastSnap = json.data;
        boundCount += 1;
      } else {
        logEvent(`Sync watchpoint ${cfg.expression} failed: ${json.error?.message || "error"}`, "error");
      }
    }
    if (lastSnap) renderDebugSnapshot(lastSnap);
    syncEditorDecorations();
    syncPeriodicDebugTimer();
    if (boundCount > 0) {
      appendOutputLine(`*** Synced ${boundCount} breakpoint(s)/watchpoint(s) to target ***`);
    }
  }
  var debugConnectInFlight = false;
  async function startDebugSession(modeOverride) {
    if (debugConnectInFlight || state.activeSession) return;
    if (!state.availableProbes.length) {
      await refreshProbeDropdowns();
    }
    const eff = resolveEffectiveRunConfig();
    const mode = modeOverride || state.debugStartMode || "live";
    const halt_on_connect = mode === "halt";
    const reset_on_connect = halt_on_connect && eff.reset_on_connect !== false;
    if (!eff.probe_serial || !eff.chip || !eff.elf_path) {
      logEvent("\u7F3A\u5C11\u63A2\u9488\u3001\u82AF\u7247\u6216 ELF \u8DEF\u5F84\uFF0C\u8BF7\u5728\u76EE\u6807\u9009\u9879 -> Debug \u4E2D\u914D\u7F6E\u3002", "error");
      await openTargetOptions("opt-tab-debug");
      return;
    }
    const body = {
      probe_serial: eff.probe_serial,
      chip: eff.chip,
      elf_path: eff.elf_path,
      whitelist_path: eff.whitelist_path || void 0,
      halt_on_connect,
      reset_on_connect
    };
    debugConnectInFlight = true;
    const toggleBtn = $("debugToggleBtn");
    if (toggleBtn) toggleBtn.disabled = true;
    try {
      openOutputPanel();
      appendOutputLine(
        halt_on_connect ? reset_on_connect ? `[${tsNow()}] *** Starting Halted Debug (SWD Reset & Halt) ***` : `[${tsNow()}] *** Starting Halted Debug (SWD Attach + Halt) ***` : `[${tsNow()}] *** Starting Live Debug (Non-Intrusive SWD, Halt=0) ***`
      );
      appendOutputLine(`Probe: ${body.probe_serial} | Chip: ${body.chip}`);
      appendOutputLine(`ELF/AXF: ${body.elf_path}`);
      appendOutputLine(`Whitelist: ${body.whitelist_path || "(Read-Only Mode)"}`);
      $("buildOutputStatus").textContent = "Connecting\u2026";
      const { json } = await api("/api/live/open", { method: "POST", body: JSON.stringify(body) });
      if (!json.ok) {
        appendOutputLine(`*** Debug FAILED: ${json.error?.code || ""} ${json.error?.message || "unknown"} ***`);
        $("buildOutputStatus").textContent = "Debug failed";
        logEvent(`Connect failed: ${json.error?.message || "unknown"}`, "error");
        return;
      }
      state.elfPath = body.elf_path;
      const d = json.data;
      appendOutputLine(`*** Debug CONNECTED: mode=${mode}, state=${d.state}, halt_count=${d.halt_call_count}, identity=${d.identity_source || "none"} ***`);
      $("buildOutputStatus").textContent = halt_on_connect ? "Debug halted" : "Debug live";
      logEvent(`Debug started (${mode}): ${d.state} (${d.probe_serial})`, "ok");
      userPausedPolling = false;
      resetLiveImpactPromptState();
      await refreshLiveStatus();
      await loadSymbols();
      await refreshAllWatchSymbols(true);
      await syncSourceBreakpointsToTarget();
      startPolling();
      await refreshMemoryUsage();
      if (halt_on_connect) activateTab("rtab-callstack");
    } finally {
      debugConnectInFlight = false;
      if (toggleBtn) toggleBtn.disabled = false;
    }
  }
  function initDebugEvents() {
    window.__mcuOnAddWatchChannel = (channel) => addSelectedVarToWatch(channel);
    window.__mcuOnBreakpointChanged = () => syncPeriodicDebugTimer();
    registerBreakpointsDialogCallbacks(
      (snap) => renderDebugSnapshot(snap),
      () => {
        syncEditorDecorations();
        renderBreakpointsList();
        syncPeriodicDebugTimer();
      }
    );
    $("tuneDialog").addEventListener("close", async () => {
      const val = $("tuneDialog").returnValue;
      $("tuneDialog").returnValue = "";
      const req = state.pendingTune;
      state.pendingTune = null;
      if (val !== "confirm" || !req) return;
      if (!isDebugStateKnown()) {
        logEvent("\u5F53\u524D\u76EE\u6807\u72B6\u6001\u672A\u77E5\uFF0C\u5DF2\u7981\u6B62\u70ED\u8C03\u53C2\u5199\u5165\u3002", "error");
        return;
      }
      const { json } = await api("/api/live/tune", { method: "POST", body: JSON.stringify(req) });
      if (!json.ok) {
        logEvent(`Tune rejected: ${json.error?.code || ""} ${json.error?.message || ""}`, "error");
        return;
      }
      addReceipt(json.data);
      logEvent(`Tune ${json.data.status}: ${json.data.variable} \u2192 ${json.data.readback_value}`, "ok");
      pollOnce();
    });
    const wireAdd = (idx, inpId, btnId) => {
      const submit = async () => {
        const name = $(inpId).value.trim();
        if (!name) return;
        const sym = await resolveSymbolFromElf(name) ?? { ...watchSymbol(name), name };
        addWatch(idx, sym);
        $(inpId).value = "";
        pollOnce();
      };
      $(btnId).addEventListener("click", submit);
      $(inpId).addEventListener("keydown", (e) => {
        if (!e.isComposing && e.key === "Enter") {
          e.preventDefault();
          submit();
        }
      });
    };
    wireAdd(1, "watch1Input", "watch1AddBtn");
    wireAdd(2, "watch2Input", "watch2AddBtn");
    $("pollToggleBtn").addEventListener("click", () => state.polling ? stopPolling(true) : startPolling(true));
    $("hzSelect").addEventListener("change", () => {
      if (state.polling) {
        stopPolling();
        startPolling();
      }
    });
    $("hexToggleBtn").addEventListener("click", () => {
      state.hexDisplay = !state.hexDisplay;
      $("hexToggleBtn").textContent = state.hexDisplay ? "Hex" : "Dec";
      renderWatchTables();
      if (state.lastDebugSnapshot) renderCallStackLocals(state.lastDebugSnapshot);
    });
    async function exportWatchCsv() {
      if (!state.activeSession) {
        logEvent("\u8BF7\u5148\u8FDB\u5165\u8C03\u8BD5\u4F1A\u8BDD\u540E\u518D\u5BFC\u51FA CSV\u3002", "error");
        return;
      }
      const pollKeys = allPollTargets().map((t2) => t2.key);
      const params = new URLSearchParams();
      if (state.activeSession?.session_id) params.set("session_id", String(state.activeSession.session_id));
      if (pollKeys.length > 0) params.set("vars", pollKeys.join(","));
      const url = `/api/live/csv${params.toString() ? `?${params.toString()}` : ""}`;
      let csvText = "";
      try {
        const res = await fetch(url);
        if (!res.ok) {
          let detail = `HTTP ${res.status}`;
          try {
            const errJson = await res.json();
            detail = errJson?.error?.message || detail;
          } catch {
            const txt = await res.text().catch(() => "");
            if (txt) detail = txt.slice(0, 160);
          }
          const msg = `\u5BFC\u51FA CSV \u5931\u8D25: ${detail}`;
          logEvent(msg, "error");
          appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
          return;
        }
        csvText = await res.text();
      } catch (err) {
        const msg = `\u5BFC\u51FA CSV \u5931\u8D25: ${err}`;
        logEvent(msg, "error");
        appendOutputLine(`[${tsNow()}] *** ${msg} ***`);
        return;
      }
      const lines = csvText.trim() ? csvText.trim().split(/\r?\n/) : [];
      const rowCount = Math.max(0, lines.length - 1);
      const now = /* @__PURE__ */ new Date();
      const pad2 = (n) => String(n).padStart(2, "0");
      const stamp = `${now.getFullYear()}${pad2(now.getMonth() + 1)}${pad2(now.getDate())}_${pad2(now.getHours())}${pad2(now.getMinutes())}${pad2(now.getSeconds())}`;
      const filename = `mcu_watch_${stamp}.csv`;
      const blob = new Blob(["\uFEFF" + csvText], { type: "text/csv;charset=utf-8" });
      if (typeof window.showSaveFilePicker === "function") {
        try {
          const handle = await window.showSaveFilePicker({
            suggestedName: filename,
            types: [{ description: "CSV \u6587\u4EF6", accept: { "text/csv": [".csv"] } }]
          });
          const writable = await handle.createWritable();
          await writable.write(blob);
          await writable.close();
          logEvent(
            rowCount === 0 ? `\u5DF2\u5BFC\u51FA CSV\uFF080 \u6761\u91C7\u6837\uFF0C\u4EC5\u8868\u5934\uFF09: ${handle.name || filename}` : `\u5DF2\u5BFC\u51FA CSV (${rowCount} \u6761\u91C7\u6837): ${handle.name || filename}`,
            rowCount === 0 ? "info" : "ok"
          );
          return;
        } catch (err) {
          if (err?.name === "AbortError") {
            logEvent("\u5DF2\u53D6\u6D88\u5BFC\u51FA CSV\u3002", "info");
            return;
          }
        }
      }
      const objUrl = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = objUrl;
      a.download = filename;
      a.style.display = "none";
      document.body.appendChild(a);
      a.click();
      a.remove();
      window.setTimeout(() => URL.revokeObjectURL(objUrl), 5e3);
      logEvent(
        rowCount === 0 ? `\u5DF2\u5BFC\u51FA CSV\uFF080 \u6761\u91C7\u6837\uFF0C\u4EC5\u8868\u5934\uFF09\uFF0C\u8BF7\u786E\u8BA4 Live Watch \u5DF2\u5F00\u542F\u91C7\u6837\u3002` : `\u5DF2\u5BFC\u51FA CSV (${rowCount} \u6761\u91C7\u6837): ${filename}`,
        rowCount === 0 ? "info" : "ok"
      );
    }
    $("exportCsvBtn").addEventListener("click", () => {
      void exportWatchCsv();
    });
    $("symSearch").addEventListener("input", () => {
      if (state.symDebounce) clearTimeout(state.symDebounce);
      state.symDebounce = window.setTimeout(loadSymbols, 150);
    });
    $("symRamOnly").addEventListener("change", loadSymbols);
    $("sym32Only").addEventListener("change", loadSymbols);
    $("dbgHaltBtn").addEventListener("click", () => runDebugAction("halt"));
    $("dbgResetBtn")?.addEventListener("click", () => debugReset(true));
    $("dbgToolbarResetBtn")?.addEventListener("click", () => debugReset(true));
    $("dbgStopBtn")?.addEventListener("click", () => $("debugToggleBtn")?.click());
    $("dbgContinueBtn").addEventListener("click", () => runDebugAction("continue"));
    $("dbgStepOverBtn")?.addEventListener("click", () => runDebugAction("step_over"));
    $("dbgStepInBtn")?.addEventListener("click", () => runDebugAction("step_in"));
    $("dbgStepOutBtn")?.addEventListener("click", () => runDebugAction("step_out"));
    $("dbgRunToCursorBtn")?.addEventListener("click", () => runToCursorLine());
    $("dbgStepBtn").addEventListener("click", () => runDebugAction("step"));
    $("bpAddBtn").addEventListener("click", async () => {
      if (!state.activeSession) return;
      const raw = $("bpAddrInput").value.trim();
      if (!raw) return;
      const flMatch = /^(.+):(\d+)$/.exec(raw);
      const body = flMatch && !raw.toLowerCase().startsWith("0x") ? { action: "set", file: flMatch[1].trim(), line: Number.parseInt(flMatch[2], 10) } : { action: "set", address: Number.parseInt(raw, raw.toLowerCase().startsWith("0x") ? 16 : 10) };
      if ("address" in body && (!Number.isFinite(body.address) || body.address <= 0)) return;
      const { json } = await api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({ ...body, session_id: state.activeSession?.session_id })
      });
      if (json.ok) {
        $("bpAddrInput").value = "";
        renderDebugSnapshot(json.data);
      } else {
        logEvent(`Set BP failed: ${json.error?.message || "error"}`, "error");
      }
    });
    $("bpSyncBtn")?.addEventListener("click", () => syncSourceBreakpointsToTarget());
    $("disasmRefreshBtn")?.addEventListener("click", () => refreshDisassembly());
    $("disasmPcBtn")?.addEventListener("click", () => {
      if ($("disasmAddrInput")) $("disasmAddrInput").value = "";
      refreshDisassembly(state.lastDebugSnapshot?.pc ?? null);
    });
    $("disasmStepInstBtn")?.addEventListener("click", () => runDebugAction("step"));
    $("disasmAddrInput")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        refreshDisassembly();
      }
    });
    $("memReadBtn")?.addEventListener("click", () => refreshMemoryDump());
    $("memSpBtn")?.addEventListener("click", () => {
      const sp = state.lastDebugSnapshot?.sp;
      if (sp != null && $("memAddrInput")) {
        memAddrUserEdited = true;
        $("memAddrInput").value = `0x${sp.toString(16).padStart(8, "0")}`;
        refreshMemoryDump(sp);
      }
    });
    $("memLenSelect")?.addEventListener("change", () => refreshMemoryDump());
    $("memWidthSelect")?.addEventListener("change", () => refreshMemoryDump());
    $("memAddrInput")?.addEventListener("input", () => {
      memAddrUserEdited = true;
    });
    $("memAddrInput")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        memAddrUserEdited = true;
        refreshMemoryDump();
      }
    });
    $("callStackToolbarBtn")?.addEventListener("click", () => {
      if (state.activeSession) activateTab("rtab-callstack");
    });
    const periodicBtn = $("menuPeriodicUpdateBtn");
    if (periodicBtn) {
      periodicBtn.textContent = state.periodicWindowUpdate ? "\u2713 Periodic Window Update" : "Periodic Window Update";
    }
    const cslMenu = $("cslContextMenu");
    if (cslMenu) {
      cslMenu.querySelectorAll("[data-csl-cmd]").forEach((btn) => {
        btn.addEventListener("click", async () => {
          const cmd = btn.dataset.cslCmd;
          const lv = cslCtxLocal;
          const fIdx = cslCtxFrameIdx;
          const snap = cslCtxSnap;
          try {
            cslMenu.hidePopover();
          } catch {
          }
          if (cmd === "hex") {
            $("hexToggleBtn")?.click();
          } else if (cmd === "showCaller" && snap && fIdx !== null && fIdx + 1 < (snap.call_stack || []).length) {
            const caller = snap.call_stack[fIdx + 1];
            state.selectedFrameIndex = fIdx + 1;
            renderCallStackLocals(snap);
            await syncHaltedPcHighlight(caller);
            if (isPanelVisible("btab-disasm")) await refreshDisassembly(caller.pc);
          } else if (cmd === "showCallee" && snap && fIdx !== null && (snap.call_stack || [])[fIdx]) {
            const callee = snap.call_stack[fIdx];
            state.selectedFrameIndex = fIdx;
            renderCallStackLocals(snap);
            await syncHaltedPcHighlight(callee);
            if (isPanelVisible("btab-disasm")) await refreshDisassembly(callee.pc);
          } else if (!lv) {
            return;
          } else if (cmd === "watch1" || cmd === "watch2") {
            const ch = cmd === "watch2" ? 2 : 1;
            addWatch(ch, {
              name: lv.name,
              address: lv.address ?? null,
              scalar_type: lv.type_name || "?"
            });
            logEvent(`Added local '${lv.name}' to Watch ${ch}`, "ok");
            pollOnce();
          } else if (cmd === "memory" && lv.address != null) {
            if ($("memAddrInput")) $("memAddrInput").value = `0x${lv.address.toString(16).padStart(8, "0")}`;
            document.body.dataset.panelOpen = "true";
            activateTab("btab-memory");
            await refreshMemoryDump(lv.address);
          } else if (cmd === "copy") {
            const val = formatLocalDisplayValue(lv);
            try {
              await navigator.clipboard.writeText(val);
            } catch {
            }
          }
        });
      });
    }
  }

  // src/project/build.ts
  var activeBuildJobId = null;
  var pendingTrustBuildMode = "build";
  function consumePendingTrustBuildMode() {
    const mode = pendingTrustBuildMode || "build";
    pendingTrustBuildMode = "build";
    return mode;
  }
  function resetBuildOutputForSwitch() {
    pendingTrustBuildMode = "build";
    clearBuildTimers();
    activeBuildJobId = null;
    setBuildingUi(false);
    state.lastBuildLog = "";
    setOutputText("");
    if ($("buildOutputStatus")) $("buildOutputStatus").textContent = "";
    renderDiagnostics([]);
  }
  function isUnderDir(fileKey, dirKey) {
    return dirKey.length > 0 && (fileKey === dirKey || fileKey.startsWith(`${dirKey}\\`));
  }
  function parentDirKey(key) {
    const idx = key.lastIndexOf("\\");
    return idx > 0 ? key.slice(0, idx) : key;
  }
  function isTabInBuildProject(tabPath, projectPath) {
    const tabKey = normalizePathKey(tabPath);
    const projKey = normalizePathKey(projectPath);
    if (!tabKey || !projKey) return false;
    if (tabKey === projKey) return true;
    if (state.project && normalizePathKey(state.project.project_path) === projKey) {
      if (isUnderDir(tabKey, normalizePathKey(state.project.base_dir))) return true;
      const targets = state.project.targets || [];
      for (const tgt of targets) {
        for (const extra of [tgt.scatter_file, tgt.startup_file, tgt.linker_script]) {
          if (extra && normalizePathKey(extra) === tabKey) return true;
        }
        for (const f of tgt.files || []) {
          const fKey = normalizePathKey(f.resolved_path || f.path);
          if (!fKey) continue;
          if (fKey === tabKey) return true;
          if (parentDirKey(fKey) === parentDirKey(tabKey)) return true;
        }
        for (const inc of tgt.include_paths || []) {
          if (isUnderDir(tabKey, normalizePathKey(inc))) return true;
        }
      }
      return false;
    }
    return isUnderDir(tabKey, parentDirKey(projKey));
  }
  function isBuildContextActive(projectKey, targetName) {
    if (normalizePathKey(state.project?.project_path || "") !== projectKey) return false;
    if (!targetName) return true;
    return (state.activeTarget?.name || "") === targetName;
  }
  function clearStaleArtifactState(statusText) {
    invalidatePendingSymbolLoads();
    state.elfPath = "";
    state.compiledBuildId = null;
    state.compiledElfPath = "";
    if (state.activeTarget) state.activeTarget.artifact_candidates = [];
    state.symbolsCache = [];
    $("symTableBody")?.replaceChildren();
    $("elfMeta")?.replaceChildren();
    $("symbolDatalist")?.replaceChildren();
    if ($("symCount")) $("symCount").textContent = statusText;
    syncFirmwareMatchUi();
  }
  function applyBuildRecordResult(rec, buildMode, projectKey, targetName) {
    if (projectKey && !isBuildContextActive(projectKey, targetName || "")) {
      if (normalizePathKey(state.project?.project_path || "") === projectKey && targetName) {
        const matchedTarget = (state.project?.targets || []).find((t2) => t2.name === targetName);
        if (matchedTarget) {
          matchedTarget.artifact_candidates = rec?.succeeded && buildMode !== "clean" && rec.artifact?.elf_path ? [rec.artifact.elf_path] : [];
        }
      }
      logEvent(`\u65E7 Target (${targetName || "default"}) \u6784\u5EFA\u5DF2\u7ED3\u675F\uFF0C\u5F53\u524D\u5DF2\u5207\u6362\uFF0C\u4FDD\u7559\u5F53\u524D Target \u7684 ELF \u4E0E\u7B26\u53F7\u3002`, "info");
      return;
    }
    if (rec?.succeeded && buildMode !== "clean" && rec.artifact?.elf_path) {
      state.elfPath = rec.artifact.elf_path;
      if (state.activeTarget) state.activeTarget.artifact_candidates = [rec.artifact.elf_path];
      loadSymbols();
      void rebindScopeChannelsForElf(rec.artifact.elf_path);
    } else {
      clearStaleArtifactState(rec?.succeeded ? "\u672A\u751F\u6210 ELF/AXF" : "\u6784\u5EFA\u5931\u8D25\uFF1A\u5DF2\u6E05\u9664\u65E7 ELF \u5F15\u7528");
    }
  }
  function setBuildingUi(active, elapsedSec = 0) {
    state.isBuilding = active;
    const btn = $("buildBtn");
    const cancelBtn = $("cancelBuildBtn");
    const status = $("buildOutputStatus");
    const bar = $("buildStatusBar");
    btn.disabled = active;
    if ($("rebuildBtn")) $("rebuildBtn").disabled = active;
    if ($("cleanBtn")) $("cleanBtn").disabled = active;
    if (cancelBtn) cancelBtn.hidden = !active;
    if (active) {
      btn.classList.add("is-building");
      $("buildLabel").textContent = `\u6784\u5EFA\u4E2D ${elapsedSec.toFixed(1)}s`;
      status.textContent = `Building\u2026 ${elapsedSec.toFixed(1)}s`;
      bar.textContent = `\u{1F528} Building ${elapsedSec.toFixed(1)}s`;
      bar.hidden = false;
    } else {
      btn.classList.remove("is-building");
      $("buildLabel").textContent = "\u6784\u5EFA";
      bar.hidden = true;
    }
  }
  async function cancelActiveBuild() {
    if (!state.isBuilding) return;
    const { json } = await api("/api/project/build/cancel", {
      method: "POST",
      body: JSON.stringify({ job_id: activeBuildJobId || void 0 })
    });
    if (json.ok) {
      appendOutputLine(`
[${tsNow()}] *** Build cancellation requested\u2026 ***`);
      logEvent("Build cancellation requested.");
    } else {
      logEvent(`Cancel failed: ${json.error?.message || "error"}`, "error");
    }
  }
  function clearBuildTimers() {
    if (state.buildJobTimer) {
      clearInterval(state.buildJobTimer);
      state.buildJobTimer = null;
    }
    if (state.buildTickTimer) {
      clearInterval(state.buildTickTimer);
      state.buildTickTimer = null;
    }
  }
  function renderDiagnostics(diags) {
    state.lastDiagnostics = diags || [];
    const tbody = $("diagTableBody");
    tbody.replaceChildren();
    state.diagErrors = 0;
    state.diagWarnings = 0;
    for (const d of state.lastDiagnostics) {
      if (d.severity === "error") state.diagErrors += 1;
      else if (d.severity === "warning") state.diagWarnings += 1;
      tbody.appendChild(el("tr", {
        class: d.file ? "clickable-row" : "",
        onclick: () => {
          if (d.file) openEditorFile(d.file, d.line || 1, d);
        }
      }, [
        el("td", { class: d.severity === "error" ? "sev-error" : "sev-warning", text: d.severity }),
        el("td", { class: "mono", text: d.file ? `${d.file}:${d.line || ""}` : "linker" }),
        el("td", { text: d.message })
      ]));
    }
    $("statusProblemsBtn").textContent = `\u2297 ${state.diagErrors}  \u26A0 ${state.diagWarnings}`;
    applyDiagnosticsToAllModels();
  }
  async function requestBuild(forceTrusted = false, buildMode = "build") {
    if (state.isBuilding) return;
    const path = state.project?.project_path;
    const target = $("targetSelect").value || void 0;
    if (!path) {
      openOutputPanel();
      appendOutputLine(`[${tsNow()}] *** Build aborted: \u8BF7\u5148\u6253\u5F00\u4E00\u4E2A .uvprojx\u3001.csolution.yml \u6216 CMake \u5DE5\u7A0B ***`);
      return;
    }
    const buildProjectKey = normalizePathKey(path);
    const buildTargetName = target || state.activeTarget?.name || "";
    const trusted = Boolean(forceTrusted || state.trustedProjects.has(path));
    const { savedNames: autoSaved, failedNames } = await saveAllDirtyTabs((tab) => isTabInBuildProject(tab.path, path));
    if (failedNames.length > 0) {
      openOutputPanel();
      appendOutputLine(`[${tsNow()}] *** Build aborted: \u6587\u4EF6\u4FDD\u5B58\u53D6\u6D88\u6216\u5931\u8D25 (${failedNames.join(", ")}) ***`);
      $("buildOutputStatus").textContent = "Aborted";
      logEvent(`Build aborted due to unsaved/conflicting file(s): ${failedNames.join(", ")}`, "error");
      return;
    }
    openOutputPanel();
    const autoSaveLine = autoSaved.length ? `[${tsNow()}] Auto-saved: ${autoSaved.join(", ")}
` : "";
    const header = `[${tsNow()}] *** ${buildMode.toUpperCase()} started: Project '${path}', Target '${target || "default"}' ***
`;
    setOutputText(header + autoSaveLine + (trusted ? "Invoking toolchain\u2026\n" : "\u7B49\u5F85\u7528\u6237\u786E\u8BA4\u6784\u5EFA\u4FE1\u4EFB\u2026\n"));
    $("buildOutputStatus").textContent = trusted ? "Starting\u2026" : "Awaiting trust\u2026";
    const { json } = await api("/api/project/build/start", {
      method: "POST",
      body: JSON.stringify({ path, target, mode: buildMode, trusted })
    });
    if (!trusted && !json.ok && json.error?.code === "UNAUTHORIZED") {
      const d = json.error.details || {};
      pendingTrustBuildMode = buildMode;
      $("buildDialogBody").textContent = `\u5DE5\u5177:   ${d.tool_path || "toolchain"}
\u76EE\u5F55:   ${d.working_dir || ""}
Target: ${d.target_or_preset || ""}
\u6A21\u5F0F:   ${buildMode}
\u811A\u672C\u6570: ${(d.scripts || []).length}`;
      $("buildDialog").showModal();
      return;
    }
    if (!json.ok) {
      appendOutputLine(`*** ${buildMode.toUpperCase()} failed to start: ${json.error?.message || "unknown"} ***`);
      $("buildOutputStatus").textContent = "Failed";
      logEvent(`Build error: ${json.error?.message || "failed"}`, "error");
      return;
    }
    const activeCtx2 = () => isBuildContextActive(buildProjectKey, buildTargetName);
    const sameProject = () => normalizePathKey(state.project?.project_path || "") === buildProjectKey;
    if (json.data?.completed && json.data?.record) {
      const rec = json.data.record;
      if (activeCtx2()) {
        state.lastBuildLog = rec.raw_log || "";
        setOutputText(header + autoSaveLine + state.lastBuildLog);
        renderDiagnostics(rec.diagnostics);
        appendOutputLine(`
*** ${buildMode.toUpperCase()} ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${rec.exit_summary}) ***`);
        $("buildOutputStatus").textContent = rec.succeeded ? "OK" : "ERR";
      }
      applyBuildRecordResult(rec, buildMode, buildProjectKey, buildTargetName);
      if (activeCtx2()) {
        refreshMemoryUsage();
      }
      return;
    }
    const { job_id, tool_path, working_dir } = json.data;
    activeBuildJobId = job_id;
    const startBanner = [
      `[${tsNow()}] *** Build started: Project '${path}', Target '${json.data.target}' ***`,
      ...autoSaved.length ? [`Auto-saved: ${autoSaved.join(", ")}`] : [],
      `Tool: ${tool_path}`,
      `WorkDir: ${working_dir}`,
      `------------------------------------------------------------`,
      ""
    ].join("\n");
    setOutputText(startBanner);
    state.buildStartMs = Date.now();
    setBuildingUi(true, 0);
    clearBuildTimers();
    state.buildTickTimer = window.setInterval(() => {
      setBuildingUi(true, (Date.now() - state.buildStartMs) / 1e3);
    }, 100);
    const pollJob = async () => {
      const { json: stJson } = await api(`/api/project/build/status?job_id=${encodeURIComponent(job_id)}`);
      if (!stJson.ok) {
        clearBuildTimers();
        setBuildingUi(false);
        if (sameProject()) {
          appendOutputLine(`*** Build status error: ${stJson.error?.message || "lost job"} ***`);
        }
        return;
      }
      const data = stJson.data;
      if (data.live_log && activeCtx2()) setOutputText(startBanner + data.live_log);
      if (!data.running) {
        clearBuildTimers();
        activeBuildJobId = null;
        setBuildingUi(false);
        if (data.cancelled) {
          if (activeCtx2()) {
            appendOutputLine(`
*** Build CANCELLED by user ***`);
            $("buildOutputStatus").textContent = "Cancelled";
            clearStaleArtifactState("\u6784\u5EFA\u5DF2\u53D6\u6D88\uFF1A\u5DF2\u6E05\u9664\u65E7 ELF \u5F15\u7528");
          }
          logEvent("Build cancelled by user.");
        } else if (data.record) {
          const rec = data.record;
          const sec = (rec.duration_ms / 1e3).toFixed(2);
          if (activeCtx2()) {
            state.lastBuildLog = rec.raw_log || data.live_log || "";
            setOutputText(startBanner + state.lastBuildLog);
            renderDiagnostics(rec.diagnostics);
            appendOutputLine(
              `
*** Build ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${rec.exit_summary}) \u2014 ${state.diagErrors} Error(s), ${state.diagWarnings} Warning(s) \u2014 Elapsed: ${sec}s ***`
            );
            $("buildOutputStatus").textContent = rec.succeeded ? `OK (${sec}s)` : `ERR (${sec}s)`;
          }
          logEvent(`Build ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${sec}s)`, rec.succeeded ? "ok" : "error");
          applyBuildRecordResult(rec, buildMode, buildProjectKey, buildTargetName);
          if (activeCtx2()) {
            refreshMemoryUsage();
          }
        } else {
          if (activeCtx2()) {
            appendOutputLine(`
*** Build ERROR: ${data.error?.message || "unknown"} ***`);
            $("buildOutputStatus").textContent = "Failed";
            clearStaleArtifactState("\u6784\u5EFA\u5931\u8D25\uFF1A\u5DF2\u6E05\u9664\u65E7 ELF \u5F15\u7528");
          }
        }
      }
    };
    await pollJob();
    if (state.isBuilding) {
      state.buildJobTimer = window.setInterval(pollJob, 250);
    }
  }

  // src/project/git.ts
  var LANE_COLORS = ["#c586c0", "#89d185", "#4fc1ff", "#e2c08d", "#f48771", "#a3e635"];
  var ROW_H = 22;
  var LANE_W = 14;
  var MID_Y = ROW_H / 2;
  var allRepos = [];
  var selectedTimelineRepoRoot = "";
  var branchDialogRepoRoot = "";
  var diffState = null;
  var changesRatio = 0.55;
  var repoOpenState = /* @__PURE__ */ new Map();
  var groupOpenState = /* @__PURE__ */ new Map();
  var commitDrafts = /* @__PURE__ */ new Map();
  function gitTargetPath() {
    return state.project?.base_dir || state.project?.project_path || void 0;
  }
  function setStatus2(text) {
    const elStatus = $("gitOpStatus");
    if (elStatus) elStatus.textContent = text;
  }
  function splitFileParts(relPath) {
    const norm = relPath.replace(/\\/g, "/");
    const idx = norm.lastIndexOf("/");
    if (idx < 0) return { name: norm, dir: "" };
    return { name: norm.slice(idx + 1), dir: norm.slice(0, idx) };
  }
  function statusClass(status) {
    const c = (status || "").trim().charAt(0).toUpperCase();
    if (c === "?" || c === "U") return "git-badge st-u";
    if (c === "A") return "git-badge st-a";
    if (c === "M") return "git-badge st-m";
    if (c === "D") return "git-badge st-d";
    if (c === "R") return "git-badge st-r";
    return "git-badge";
  }
  function stopSummaryToggle(node) {
    node.addEventListener("click", (e) => e.stopPropagation());
    node.addEventListener("keydown", (e) => {
      if (e.key === " " || e.key === "Enter") e.stopPropagation();
    });
  }
  function syncPaneSplitLayout() {
    const changesPane = $("gitChangesPane");
    const timelinePane = $("gitTimelinePane");
    const splitter = $("gitPaneSplitter");
    const changesBtn = $("gitChangesToggle");
    const timelineBtn = $("gitTimelineToggle");
    if (!changesPane || !timelinePane) return;
    const cOpen = changesPane.dataset.open !== "false";
    const tOpen = timelinePane.dataset.open !== "false";
    if (changesBtn) {
      changesBtn.setAttribute("aria-expanded", String(cOpen));
      const chev = changesBtn.querySelector(".git-chevron");
      if (chev) chev.textContent = cOpen ? "\u25BE" : "\u25B8";
    }
    if (timelineBtn) {
      timelineBtn.setAttribute("aria-expanded", String(tOpen));
      const chev = timelineBtn.querySelector(".git-chevron");
      if (chev) chev.textContent = tOpen ? "\u25BE" : "\u25B8";
    }
    if (cOpen && tOpen) {
      if (splitter) splitter.hidden = false;
      changesPane.style.flex = `${changesRatio} 1 0`;
      timelinePane.style.flex = `${(1 - changesRatio).toFixed(4)} 1 0`;
    } else {
      if (splitter) splitter.hidden = true;
      changesPane.style.flex = "";
      timelinePane.style.flex = "";
    }
  }
  function renderFileRow(repoRoot, e, isStaged) {
    const { name, dir } = splitFileParts(e.path);
    const badgeText = e.untracked ? "U" : e.status || (isStaged ? "S" : "M");
    const row = el("div", { class: "git-file-row" });
    row.appendChild(el("button", {
      type: "button",
      class: "git-file-btn",
      title: `${e.resolved_path} (\u70B9\u51FB\u67E5\u770B Diff)`,
      onclick: () => openGitDiff(repoRoot, e.path, isStaged)
    }, [
      createFileIcon(name),
      el("span", { class: "git-file-name", text: name }),
      dir ? el("span", { class: "git-file-dir", text: dir }) : null
    ]));
    const actWrap = el("span", { class: "git-file-actions" });
    if (isStaged) {
      actWrap.appendChild(el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "-",
        title: "\u53D6\u6D88\u6682\u5B58 (Unstage)",
        onclick: () => unstageFiles(repoRoot, [e.path], false)
      }));
    } else {
      actWrap.appendChild(el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "\u21B6",
        title: "\u653E\u5F03\u66F4\u6539 (Discard)",
        onclick: () => discardFile(repoRoot, e.path, Boolean(e.untracked))
      }));
      actWrap.appendChild(el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "+",
        title: "\u6682\u5B58 (Stage)",
        onclick: () => stageFiles(repoRoot, [e.path], false)
      }));
    }
    actWrap.appendChild(el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "\u2197",
      title: "\u6253\u5F00\u6587\u4EF6",
      onclick: () => openEditorFile(e.resolved_path, 1, null, true)
    }));
    row.appendChild(actWrap);
    row.appendChild(el("span", { class: statusClass(badgeText), text: badgeText }));
    return row;
  }
  function renderRepoNode(repo, isPrimary) {
    const root = repo.root;
    const entries = repo.entries || [];
    const staged = entries.filter((e) => e.staged);
    const unstaged = entries.filter((e) => e.unstaged || e.untracked);
    const det = el("details", {
      class: isPrimary ? "git-repo-node is-root" : "git-repo-node is-submodule"
    });
    const savedOpen = repoOpenState.get(root);
    det.open = savedOpen !== void 0 ? savedOpen : isPrimary || entries.length > 0;
    det.addEventListener("toggle", () => repoOpenState.set(root, det.open));
    const summary = el("summary", { class: "git-repo-summary" });
    summary.appendChild(el("span", {
      class: "git-repo-icon",
      text: isPrimary ? "\u25EB" : "\u229F",
      "aria-hidden": "true"
    }));
    summary.appendChild(el("span", {
      class: "git-repo-name",
      text: repo.name || root.split(/[\\/]/).pop() || "repo",
      title: root
    }));
    if (repo.rel_path) {
      summary.appendChild(el("span", {
        class: "git-repo-rel mono",
        text: repo.rel_path,
        title: repo.rel_path
      }));
    }
    const actions = el("span", { class: "git-repo-actions" });
    const brSel = el("select", {
      class: "git-branch-select",
      "aria-label": `\u5207\u6362 ${repo.name} \u5206\u652F`,
      title: `\u5206\u652F: ${repo.branch || "HEAD"}`
    });
    stopSummaryToggle(brSel);
    for (const b of repo.branches || []) {
      const opt = el("option", { value: b.name, text: b.name });
      if (b.current) opt.selected = true;
      brSel.appendChild(opt);
    }
    brSel.addEventListener("change", () => {
      if (brSel.value) switchBranch(root, brSel.value, false);
    });
    actions.appendChild(brSel);
    if (repo.ahead > 0 || repo.behind > 0) {
      actions.appendChild(el("span", {
        class: "git-sync-pill mono",
        text: `\u2191${repo.ahead}\u2193${repo.behind}`,
        title: `\u9886\u5148 ${repo.ahead} / \u843D\u540E ${repo.behind}`
      }));
    }
    const newBrBtn = el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "+",
      title: `\u5728 ${repo.name} \u65B0\u5EFA\u5206\u652F`,
      onclick: () => openCreateBranchDialog(root)
    });
    stopSummaryToggle(newBrBtn);
    actions.appendChild(newBrBtn);
    actions.appendChild(el("span", {
      class: "git-count-pill",
      text: String(entries.length),
      title: `\u5171 ${entries.length} \u9879\u66F4\u6539`
    }));
    summary.appendChild(actions);
    det.appendChild(summary);
    const body = el("div", { class: "git-repo-body" });
    const msgArea = el("textarea", {
      rows: "2",
      placeholder: `\u6D88\u606F (Ctrl+Enter \u5728 \u201C${repo.branch || "HEAD"}\u201D \u63D0\u4EA4)`,
      "aria-label": `${repo.name} \u63D0\u4EA4\u8BF4\u660E`
    });
    msgArea.value = commitDrafts.get(root) || "";
    msgArea.addEventListener("input", () => commitDrafts.set(root, msgArea.value));
    msgArea.addEventListener("keydown", (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        e.preventDefault();
        commitChanges(root, msgArea);
      }
    });
    body.appendChild(msgArea);
    body.appendChild(el("div", { class: "git-commit-bar" }, [
      el("button", {
        type: "button",
        class: "btn btn-primary btn-xs",
        text: "\u2713 \u63D0\u4EA4",
        onclick: () => commitChanges(root, msgArea)
      })
    ]));
    if (staged.length) {
      const sKey = `${root}::staged`;
      const gDet = el("details", { class: "git-group" });
      gDet.open = groupOpenState.get(sKey) ?? true;
      gDet.addEventListener("toggle", () => groupOpenState.set(sKey, gDet.open));
      const gSummary = el("summary", { class: "git-group-summary" }, [
        el("span", { text: "\u5DF2\u6682\u5B58\u7684\u66F4\u6539" })
      ]);
      const gAct = el("span", { class: "git-group-actions" });
      const unstageAllBtn = el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "-",
        title: "\u53D6\u6D88\u5168\u90E8\u6682\u5B58",
        onclick: () => unstageFiles(root, [], true)
      });
      stopSummaryToggle(unstageAllBtn);
      gAct.appendChild(unstageAllBtn);
      gAct.appendChild(el("span", { class: "git-count-pill", text: String(staged.length) }));
      gSummary.appendChild(gAct);
      gDet.appendChild(gSummary);
      const gBody = el("div", { class: "git-group-body" });
      for (const e of staged) gBody.appendChild(renderFileRow(root, e, true));
      gDet.appendChild(gBody);
      body.appendChild(gDet);
    }
    if (unstaged.length) {
      const uKey = `${root}::changes`;
      const gDet = el("details", { class: "git-group" });
      gDet.open = groupOpenState.get(uKey) ?? true;
      gDet.addEventListener("toggle", () => groupOpenState.set(uKey, gDet.open));
      const gSummary = el("summary", { class: "git-group-summary" }, [
        el("span", { text: "\u66F4\u6539" })
      ]);
      const gAct = el("span", { class: "git-group-actions" });
      const stageAllBtn = el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "+",
        title: "\u6682\u5B58\u5168\u90E8\u66F4\u6539",
        onclick: () => stageFiles(root, [], true)
      });
      stopSummaryToggle(stageAllBtn);
      gAct.appendChild(stageAllBtn);
      gAct.appendChild(el("span", { class: "git-count-pill", text: String(unstaged.length) }));
      gSummary.appendChild(gAct);
      gDet.appendChild(gSummary);
      const gBody = el("div", { class: "git-group-body" });
      for (const e of unstaged) gBody.appendChild(renderFileRow(root, e, false));
      gDet.appendChild(gBody);
      body.appendChild(gDet);
    }
    if (!staged.length && !unstaged.length) {
      body.appendChild(el("div", {
        class: "muted small",
        text: `\u5DE5\u4F5C\u533A\u5E72\u51C0 (${repo.branch || "HEAD"})`
      }));
    }
    det.appendChild(body);
    return det;
  }
  var SVG_NS = "http://www.w3.org/2000/svg";
  function svgEl(tag, attrs) {
    const node = document.createElementNS(SVG_NS, tag);
    for (const [k, v] of Object.entries(attrs)) {
      node.setAttribute(k, String(v));
    }
    return node;
  }
  function laneX(col) {
    return col * LANE_W + 9;
  }
  function computeSwimlanes(commits) {
    const active = [];
    let nextColor2 = 0;
    const pickColor = () => LANE_COLORS[nextColor2++ % LANE_COLORS.length];
    const rows = [];
    let globalMax = 1;
    for (const c of commits) {
      const hash = c.full_hash || c.hash;
      const parents = c.parents || [];
      const matchCols = [];
      for (let i = 0; i < active.length; i++) {
        if (active[i].hash === hash) matchCols.push(i);
      }
      const beforeLanes = active.map((l) => ({ ...l }));
      let col;
      let color;
      const mergeInCols = [];
      if (matchCols.length > 0) {
        col = matchCols[0];
        color = active[col].color;
        for (let k = 1; k < matchCols.length; k++) {
          const mc = matchCols[k];
          mergeInCols.push({ fromCol: mc, color: active[mc].color });
          active[mc].hash = null;
        }
      } else {
        const free = active.findIndex((l) => l.hash === null);
        if (free >= 0) {
          col = free;
          color = c.is_incoming ? "#89d185" : pickColor();
          active[col] = { hash, color };
        } else {
          col = active.length;
          color = c.is_incoming ? "#89d185" : pickColor();
          active.push({ hash, color });
        }
      }
      const branchOutCols = [];
      if (parents.length === 0) {
        active[col].hash = null;
      } else {
        const p0 = parents[0];
        const existingP0 = active.findIndex((l, idx) => idx !== col && l.hash === p0);
        if (existingP0 >= 0) {
          active[col].hash = null;
          branchOutCols.push({ toCol: existingP0, color });
        } else {
          active[col].hash = p0;
        }
        for (let p = 1; p < parents.length; p++) {
          const ph = parents[p];
          const exist = active.findIndex((l) => l.hash === ph);
          if (exist >= 0) {
            branchOutCols.push({ toCol: exist, color: active[exist].color });
          } else {
            const empty = active.findIndex((l) => l.hash === null);
            const pColor = pickColor();
            if (empty >= 0) {
              active[empty] = { hash: ph, color: pColor };
              branchOutCols.push({ toCol: empty, color: pColor });
            } else {
              const newIdx = active.length;
              active.push({ hash: ph, color: pColor });
              branchOutCols.push({ toCol: newIdx, color: pColor });
            }
          }
        }
      }
      while (active.length > 0 && active[active.length - 1].hash === null) {
        active.pop();
      }
      const afterLanes = active.map((l) => ({ ...l }));
      const maxCols = Math.max(col + 1, beforeLanes.length, afterLanes.length);
      if (maxCols > globalMax) globalMax = maxCols;
      rows.push({
        commit: c,
        col,
        color: c.is_incoming ? "#89d185" : color,
        incomingCount: matchCols.length,
        beforeLanes,
        afterLanes,
        mergeInCols,
        branchOutCols,
        maxCols
      });
    }
    for (const r of rows) r.maxCols = Math.min(Math.max(globalMax, 1), 6);
    return rows;
  }
  function buildRowSvg(r, svgWidth) {
    const svg = svgEl("svg", {
      class: "git-graph-svg",
      width: svgWidth,
      height: ROW_H,
      viewBox: `0 0 ${svgWidth} ${ROW_H}`,
      "aria-hidden": "true"
    });
    const cx = laneX(r.col);
    const strokeDash = r.commit.is_incoming ? "2 2" : "";
    const lanesN = Math.max(r.beforeLanes.length, r.afterLanes.length);
    for (let i = 0; i < lanesN; i++) {
      if (i === r.col) continue;
      const b = r.beforeLanes[i];
      const a = r.afterLanes[i];
      const isMergedIn = r.mergeInCols.some((m) => m.fromCol === i);
      const isBranchedOut = r.branchOutCols.some((m) => m.toCol === i);
      if (b?.hash && a?.hash && !isMergedIn) {
        svg.appendChild(svgEl("line", {
          x1: laneX(i),
          y1: 0,
          x2: laneX(i),
          y2: ROW_H,
          stroke: b.color,
          "stroke-width": 1.8,
          "stroke-linecap": "round"
        }));
      } else if (b?.hash && !isMergedIn) {
        svg.appendChild(svgEl("line", {
          x1: laneX(i),
          y1: 0,
          x2: laneX(i),
          y2: MID_Y,
          stroke: b.color,
          "stroke-width": 1.8
        }));
      } else if (a?.hash && !isBranchedOut) {
        svg.appendChild(svgEl("line", {
          x1: laneX(i),
          y1: MID_Y,
          x2: laneX(i),
          y2: ROW_H,
          stroke: a.color,
          "stroke-width": 1.8
        }));
      }
    }
    if (r.incomingCount > 0) {
      const attrs = {
        x1: cx,
        y1: 0,
        x2: cx,
        y2: MID_Y,
        stroke: r.color,
        "stroke-width": 1.8
      };
      if (strokeDash) attrs["stroke-dasharray"] = strokeDash;
      svg.appendChild(svgEl("line", attrs));
    }
    if (r.afterLanes[r.col]?.hash) {
      const attrs = {
        x1: cx,
        y1: MID_Y,
        x2: cx,
        y2: ROW_H,
        stroke: r.color,
        "stroke-width": 1.8
      };
      if (strokeDash) attrs["stroke-dasharray"] = strokeDash;
      svg.appendChild(svgEl("line", attrs));
    }
    for (const m of r.mergeInCols) {
      const fx = laneX(m.fromCol);
      svg.appendChild(svgEl("path", {
        d: `M ${fx} 0 C ${fx} ${MID_Y - 2}, ${cx} ${MID_Y - 5}, ${cx} ${MID_Y}`,
        fill: "none",
        stroke: m.color,
        "stroke-width": 1.8
      }));
    }
    for (const b of r.branchOutCols) {
      const tx = laneX(b.toCol);
      svg.appendChild(svgEl("path", {
        d: `M ${cx} ${MID_Y} C ${cx} ${MID_Y + 6}, ${tx} ${MID_Y + 2}, ${tx} ${ROW_H}`,
        fill: "none",
        stroke: b.color,
        "stroke-width": 1.8
      }));
    }
    if (r.commit.is_head) {
      svg.appendChild(svgEl("circle", {
        cx,
        cy: MID_Y,
        r: 4.3,
        fill: "var(--surface)",
        stroke: r.color,
        "stroke-width": 2.2
      }));
    } else if (r.commit.is_incoming) {
      svg.appendChild(svgEl("circle", {
        cx,
        cy: MID_Y,
        r: 3.5,
        fill: "#89d185"
      }));
    } else {
      svg.appendChild(svgEl("circle", {
        cx,
        cy: MID_Y,
        r: 3.3,
        fill: r.color
      }));
    }
    return svg;
  }
  function buildIncomingSepRow(upstream, svgWidth) {
    const svg = svgEl("svg", {
      class: "git-graph-svg",
      width: svgWidth,
      height: ROW_H,
      viewBox: `0 0 ${svgWidth} ${ROW_H}`,
      "aria-hidden": "true"
    });
    const cx = laneX(0);
    svg.appendChild(svgEl("line", {
      x1: cx,
      y1: 0,
      x2: cx,
      y2: ROW_H,
      stroke: "#89d185",
      "stroke-width": 1.5,
      "stroke-dasharray": "2 2"
    }));
    svg.appendChild(svgEl("circle", {
      cx,
      cy: MID_Y,
      r: 4,
      fill: "var(--surface)",
      stroke: "#89d185",
      "stroke-width": 1.5,
      "stroke-dasharray": "2 2"
    }));
    return el("div", { class: "git-graph-incoming-sep" }, [
      svg,
      el("span", { text: `\u4F20\u5165\u7684\u66F4\u6539 ${upstream}`.trim() })
    ]);
  }
  function renderTimeline() {
    const sel = $("gitTimelineRepoSelect");
    const scopeSel = $("gitTimelineScopeSelect");
    const box = $("gitTimelineList");
    if (!box) return;
    if (sel) {
      const nameCounts = /* @__PURE__ */ new Map();
      for (const r of allRepos) {
        const n = r.name || "";
        nameCounts.set(n, (nameCounts.get(n) || 0) + 1);
      }
      sel.replaceChildren();
      for (const r of allRepos) {
        const dup = (nameCounts.get(r.name || "") || 0) > 1;
        const label = dup && r.rel_path ? `${r.name} (${r.rel_path})` : r.name || r.root;
        const opt = el("option", { value: r.root, text: label });
        if (r.root === selectedTimelineRepoRoot) opt.selected = true;
        sel.appendChild(opt);
      }
    }
    box.replaceChildren();
    const repo = allRepos.find((r) => r.root === selectedTimelineRepoRoot) || allRepos[0];
    if (!repo) {
      box.textContent = "\u672A\u68C0\u6D4B\u5230 Git \u4ED3\u5E93\u3002";
      return;
    }
    const scope = scopeSel?.value || "all";
    let commits = repo.graph || [];
    if (scope === "current") {
      commits = commits.filter((c) => c.on_current_branch !== false);
    }
    if (!commits.length) {
      box.textContent = repo.unborn ? "\u5C1A\u65E0\u63D0\u4EA4\u8BB0\u5F55\uFF08unborn \u5206\u652F\uFF09\u3002" : "\u6682\u65E0\u63D0\u4EA4\u8BB0\u5F55\u3002";
      return;
    }
    const layout = computeSwimlanes(commits);
    const svgWidth = Math.max(18, (layout[0]?.maxCols || 1) * LANE_W + 6);
    let sawIncoming = false;
    let emittedSep = false;
    for (const r of layout) {
      const c = r.commit;
      if (c.is_incoming) {
        sawIncoming = true;
      } else if (sawIncoming && !emittedSep) {
        emittedSep = true;
        box.appendChild(buildIncomingSepRow(repo.upstream || "", svgWidth));
      }
      const refsWrap = el("span", { class: "git-graph-refs" });
      for (const rf of c.refs || []) {
        const cls = rf.kind === "head" ? "git-ref-pill git-ref-head" : rf.kind === "remote" ? "git-ref-pill git-ref-remote" : rf.kind === "tag" ? "git-ref-pill git-ref-tag" : "git-ref-pill git-ref-local";
        const prefix = rf.kind === "head" ? "\u25CE " : rf.kind === "remote" ? "\u2601 " : rf.kind === "tag" ? "\u{1F3F7} " : "";
        refsWrap.appendChild(el("span", { class: cls, text: `${prefix}${rf.name}`, title: rf.name }));
      }
      const rowCls = c.is_head ? "git-graph-row head" : c.is_incoming ? "git-graph-row incoming" : "git-graph-row";
      box.appendChild(el("button", {
        type: "button",
        class: rowCls,
        title: `${c.hash} \xB7 ${c.subject}
${c.author} \xB7 ${c.relative_time}`,
        onclick: () => openCommitDetail(repo.root, c.hash, c.subject)
      }, [
        buildRowSvg(r, svgWidth),
        el("span", { class: "git-graph-main" }, [
          el("span", { class: "git-graph-subject", text: c.subject || "(no message)" }),
          c.author ? el("span", { class: "git-graph-author", text: c.author }) : null
        ]),
        (c.refs || []).length ? refsWrap : null
      ]));
    }
  }
  async function loadGitStatus() {
    const container = $("gitReposContainer");
    const totalBadge = $("gitTotalCount");
    const activityCount = $("gitActivityCount");
    activityCount.hidden = true;
    if (!container) return;
    const p = gitTargetPath();
    const url = p ? `/api/project/git?path=${encodeURIComponent(p)}` : "/api/project/git";
    const { json } = await api(url);
    container.replaceChildren();
    if (!json.ok || !json.data) {
      allRepos = [];
      if (totalBadge) totalBadge.textContent = "0";
      container.textContent = "Git \u72B6\u6001\u8BFB\u53D6\u5931\u8D25\u3002";
      renderTimeline();
      return;
    }
    const d = json.data;
    allRepos = [
      ...d.is_repo ? [d] : [],
      ...(d.submodules || []).filter((s) => s.is_repo)
    ];
    if (!allRepos.length) {
      if (totalBadge) totalBadge.textContent = "0";
      container.textContent = "\u5F53\u524D\u76EE\u5F55\u53CA\u5B50\u76EE\u5F55\u672A\u68C0\u6D4B\u5230 Git \u4ED3\u5E93\u3002";
      renderTimeline();
      return;
    }
    const totalEntries = allRepos.reduce((acc, r) => acc + (r.entries?.length || 0), 0);
    if (totalBadge) totalBadge.textContent = String(totalEntries);
    activityCount.textContent = String(totalEntries);
    activityCount.hidden = !totalEntries;
    if (!selectedTimelineRepoRoot || !allRepos.some((r) => r.root === selectedTimelineRepoRoot)) {
      selectedTimelineRepoRoot = allRepos[0].root;
    }
    allRepos.forEach((repo, idx) => {
      container.appendChild(renderRepoNode(repo, idx === 0));
    });
    renderTimeline();
  }
  async function stageFiles(repoRoot, files, all) {
    const { json } = await api("/api/project/git/stage", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, files, all })
    });
    if (!json.ok) {
      setStatus2(`\u6682\u5B58\u5931\u8D25: ${json.error?.message || "error"}`);
      logEvent(`Git stage failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    setStatus2(all ? "\u5DF2\u6682\u5B58\u5168\u90E8\u66F4\u6539" : `\u5DF2\u6682\u5B58 ${files.join(", ")}`);
    await loadGitStatus();
  }
  async function unstageFiles(repoRoot, files, all) {
    const { json } = await api("/api/project/git/unstage", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, files, all })
    });
    if (!json.ok) {
      setStatus2(`\u53D6\u6D88\u6682\u5B58\u5931\u8D25: ${json.error?.message || "error"}`);
      logEvent(`Git unstage failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    setStatus2(all ? "\u5DF2\u53D6\u6D88\u5168\u90E8\u6682\u5B58" : `\u5DF2\u53D6\u6D88\u6682\u5B58 ${files.join(", ")}`);
    await loadGitStatus();
  }
  async function discardFile(repoRoot, file, untracked) {
    const msg = untracked ? `\u786E\u5B9A\u5220\u9664\u672A\u8DDF\u8E2A\u6587\u4EF6 "${file}"\uFF1F\u6B64\u64CD\u4F5C\u4E0D\u53EF\u64A4\u9500\u3002` : `\u786E\u5B9A\u653E\u5F03 "${file}" \u7684\u672A\u6682\u5B58\u4FEE\u6539\uFF1F`;
    if (!window.confirm(msg)) return;
    const { json } = await api("/api/project/git/discard", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, file, untracked })
    });
    if (!json.ok) {
      setStatus2(`\u653E\u5F03\u5931\u8D25: ${json.error?.message || "error"}`);
      logEvent(`Git discard failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    setStatus2(`\u5DF2\u653E\u5F03 ${file}`);
    await loadGitStatus();
  }
  async function commitChanges(repoRoot, inputEl) {
    const message = inputEl.value.trim();
    if (!message) {
      setStatus2("\u8BF7\u8F93\u5165\u63D0\u4EA4\u8BF4\u660E\u3002");
      inputEl.focus();
      return;
    }
    const { json } = await api("/api/project/git/commit", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, message, amend: false })
    });
    if (!json.ok) {
      setStatus2(`\u63D0\u4EA4\u5931\u8D25: ${json.error?.message || "error"}`);
      logEvent(`Git commit failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    commitDrafts.delete(repoRoot);
    inputEl.value = "";
    const h = json.data?.hash || "";
    setStatus2(`\u5DF2\u63D0\u4EA4 ${h}`);
    logEvent(`Git commit ${h}: ${json.data?.summary || message}`, "ok");
    await loadGitStatus();
  }
  async function switchBranch(repoRoot, branch, create = false) {
    if (!branch.trim()) return;
    const { json } = await api("/api/project/git/branch", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, branch: branch.trim(), create })
    });
    if (!json.ok) {
      setStatus2(`\u5206\u652F\u5207\u6362\u5931\u8D25: ${json.error?.message || "error"}`);
      logEvent(`Git branch failed: ${json.error?.message || "error"}`, "error");
      await loadGitStatus();
      return;
    }
    setStatus2(create ? `\u5DF2\u521B\u5EFA\u5E76\u5207\u6362\u81F3 ${branch}` : `\u5DF2\u5207\u6362\u81F3 ${branch}`);
    logEvent(`Git branch -> ${branch} (create=${create})`, "ok");
    await loadGitStatus();
  }
  function openCreateBranchDialog(repoRoot) {
    const dlg = $("gitBranchDialog");
    if (!dlg) return;
    branchDialogRepoRoot = repoRoot || selectedTimelineRepoRoot || allRepos[0]?.root || "";
    $("gitNewBranchInput").value = "";
    dlg.showModal();
  }
  function renderDiffText(pre, diff) {
    pre.replaceChildren();
    if (!diff.trim()) {
      pre.textContent = "\uFF08\u65E0\u5DEE\u5F02\u5185\u5BB9\uFF09";
      return;
    }
    for (const line of diff.split("\n")) {
      let cls = "diff-line";
      if (line.startsWith("+") && !line.startsWith("+++")) cls += " diff-add";
      else if (line.startsWith("-") && !line.startsWith("---")) cls += " diff-del";
      else if (line.startsWith("@@") || line.startsWith("diff --git") || line.startsWith("commit ")) {
        cls += " diff-hunk";
      }
      pre.appendChild(el("span", { class: cls, text: line || " " }));
    }
  }
  async function openGitDiff(repoRoot, file, staged) {
    const dlg = $("gitDiffDialog");
    if (!dlg) return;
    diffState = { repoRoot, file, staged, isStaged: staged };
    $("git-diff-title").textContent = `Git Diff \xB7 ${file} (${staged ? "\u5DF2\u6682\u5B58" : "\u5DE5\u4F5C\u533A"})`;
    $("gitDiffToggleStagedBtn").hidden = false;
    $("gitDiffStageBtn").hidden = false;
    $("gitDiffStageBtn").textContent = staged ? "\u53D6\u6D88\u6682\u5B58" : "\u6682\u5B58\u6B64\u6587\u4EF6";
    const { json } = await api("/api/project/git/diff", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, file, staged })
    });
    const pre = $("gitDiffView");
    if (!json.ok) {
      pre.textContent = `Diff \u52A0\u8F7D\u5931\u8D25: ${json.error?.message || "error"}`;
    } else {
      renderDiffText(pre, json.data?.diff || "");
    }
    if (!dlg.open) dlg.showModal();
  }
  async function openCommitDetail(repoRoot, hash, subject) {
    const dlg = $("gitDiffDialog");
    if (!dlg) return;
    diffState = null;
    $("git-diff-title").textContent = `Commit ${hash} \xB7 ${subject}`;
    $("gitDiffToggleStagedBtn").hidden = true;
    $("gitDiffStageBtn").hidden = true;
    const { json } = await api("/api/project/git/show", {
      method: "POST",
      body: JSON.stringify({ path: repoRoot, hash })
    });
    const pre = $("gitDiffView");
    if (!json.ok) {
      pre.textContent = `\u63D0\u4EA4\u8BE6\u60C5\u52A0\u8F7D\u5931\u8D25: ${json.error?.message || "error"}`;
    } else {
      renderDiffText(pre, json.data?.diff || "");
    }
    if (!dlg.open) dlg.showModal();
  }
  function initGitEvents() {
    const changesPane = $("gitChangesPane");
    const timelinePane = $("gitTimelinePane");
    $("gitChangesToggle")?.addEventListener("click", () => {
      if (!changesPane) return;
      changesPane.dataset.open = changesPane.dataset.open === "false" ? "true" : "false";
      syncPaneSplitLayout();
    });
    $("gitTimelineToggle")?.addEventListener("click", () => {
      if (!timelinePane) return;
      timelinePane.dataset.open = timelinePane.dataset.open === "false" ? "true" : "false";
      syncPaneSplitLayout();
    });
    const splitter = $("gitPaneSplitter");
    const host = $("gitSidebarPanes");
    if (splitter && host) {
      let dragging = false;
      splitter.addEventListener("pointerdown", (e) => {
        dragging = true;
        splitter.classList.add("dragging");
        splitter.setPointerCapture?.(e.pointerId);
        e.preventDefault();
      });
      splitter.addEventListener("pointermove", (e) => {
        if (!dragging) return;
        const rect = host.getBoundingClientRect();
        if (rect.height < 120) return;
        const raw = (e.clientY - rect.top) / rect.height;
        changesRatio = Math.max(0.18, Math.min(0.82, raw));
        syncPaneSplitLayout();
      });
      const endDrag = () => {
        if (!dragging) return;
        dragging = false;
        splitter.classList.remove("dragging");
      };
      splitter.addEventListener("pointerup", endDrag);
      splitter.addEventListener("pointercancel", endDrag);
    }
    syncPaneSplitLayout();
    $("gitTimelineRepoSelect")?.addEventListener("change", (e) => {
      selectedTimelineRepoRoot = e.target.value;
      renderTimeline();
    });
    $("gitTimelineScopeSelect")?.addEventListener("change", renderTimeline);
    $("gitTimelineHeadBtn")?.addEventListener("click", () => {
      const headRow = $("gitTimelineList")?.querySelector?.(".git-graph-row.head");
      headRow?.scrollIntoView({ block: "center", behavior: "smooth" });
    });
    $("gitTimelineRefreshBtn")?.addEventListener("click", loadGitStatus);
    $("gitBranchDialog")?.addEventListener("close", () => {
      const dlg = $("gitBranchDialog");
      const val = dlg.returnValue;
      dlg.returnValue = "";
      if (val === "create") {
        const name = $("gitNewBranchInput").value.trim();
        if (name && branchDialogRepoRoot) switchBranch(branchDialogRepoRoot, name, true);
      }
    });
    $("gitDiffToggleStagedBtn")?.addEventListener("click", () => {
      if (diffState) openGitDiff(diffState.repoRoot, diffState.file, !diffState.staged);
    });
    $("gitDiffStageBtn")?.addEventListener("click", async () => {
      if (!diffState) return;
      if (diffState.isStaged) await unstageFiles(diffState.repoRoot, [diffState.file], false);
      else await stageFiles(diffState.repoRoot, [diffState.file], false);
      $("gitDiffDialog").close();
    });
  }

  // src/project/packs.ts
  var packsOverview = null;
  async function loadPacks() {
    const projPath = state.project?.project_path || "";
    const target = state.activeTarget?.name || "";
    const params = new URLSearchParams();
    if (projPath) params.set("project_path", projPath);
    if (target) params.set("target", target);
    const { json } = await api(`/api/packs/list?${params.toString()}`);
    if (!json.ok) {
      logEvent(`Packs scan failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    packsOverview = json.data;
    renderPacks();
  }
  function renderPacks() {
    const rootInfo = $("packRootInfo");
    const projList = $("packList");
    const instList = $("installedPackList");
    const filterInput = $("packFilterInput");
    if (!projList) return;
    projList.replaceChildren();
    if (instList) instList.replaceChildren();
    if (rootInfo && packsOverview) {
      rootInfo.textContent = `\u9ED8\u8BA4\u5B89\u88C5\u76EE\u5F55: ${packsOverview.default_root || "(\u672A\u914D\u7F6E)"} \xB7 \u5DF2\u5B89\u88C5 ${packsOverview.installed_packs?.length || 0} \u4E2A`;
    }
    const projectPacks = packsOverview?.project_packs || (state.activeTarget?.packs || []).map((p) => ({
      vendor: p.vendor,
      name: p.name,
      version: p.version,
      installed: false,
      exact_match: false,
      installed_versions: [],
      download_url: `https://www.keil.com/pack/${p.vendor}.${p.name}.${p.version}.pack`
    }));
    if (!projectPacks.length) {
      projList.appendChild(el("div", { class: "muted small", text: "\u65E0 Pack/RTE \u5F15\u7528\u3002" }));
    } else {
      for (const p of projectPacks) {
        const badgeCls = p.installed ? "pack-badge-ok" : "pack-badge-miss";
        const badgeText = p.exact_match ? "\u5DF2\u5B89\u88C5" : p.installed ? `\u5DF2\u88C5 (${(p.installed_versions || []).join(",")})` : "\u672A\u5B89\u88C5";
        const card = el("div", { class: "seg-item mono" }, [
          el("div", { class: "pack-card-head" }, [
            el("strong", { text: `${p.vendor}::${p.name}` }),
            el("span", { class: badgeCls, text: badgeText })
          ]),
          el("div", { class: "pack-card-head" }, [
            el("span", { class: "muted", text: `version ${p.version}` }),
            !p.exact_match ? el("button", {
              type: "button",
              class: "btn btn-xs",
              text: "\u5B89\u88C5",
              onclick: () => openPackInstallDialog(p.download_url)
            }) : null
          ])
        ]);
        projList.appendChild(card);
      }
    }
    if (instList) {
      const q = (filterInput?.value || "").trim().toLowerCase();
      const installed = (packsOverview?.installed_packs || []).filter((p) => {
        if (!q) return true;
        return `${p.vendor} ${p.name} ${p.version} ${p.description}`.toLowerCase().includes(q);
      });
      if (!installed.length) {
        instList.appendChild(el("div", { class: "muted small", text: "\u672A\u68C0\u6D4B\u5230\u5339\u914D\u7684\u5DF2\u5B89\u88C5 Packs\u3002" }));
      } else {
        for (const p of installed.slice(0, 80)) {
          instList.appendChild(el("div", { class: "seg-item mono" }, [
            el("div", { class: "pack-card-head" }, [
              el("strong", { text: `${p.vendor}::${p.name}` }),
              el("button", {
                type: "button",
                class: "btn btn-xs",
                text: "\u5378\u8F7D",
                onclick: () => uninstallPack(p)
              })
            ]),
            el("div", { class: "muted", text: `v${p.version} \xB7 SVD:${p.svd_count} FLM:${p.flm_count}` })
          ]));
        }
      }
    }
  }
  function openPackInstallDialog(prefillUrl = "") {
    const dlg = $("packInstallDialog");
    if (!dlg) return;
    const sel = $("packInstallRoot");
    sel.replaceChildren();
    const roots = packsOverview?.pack_roots || [];
    if (roots.length) {
      for (const r of roots) {
        const opt = el("option", { value: r, text: r });
        if (r === packsOverview?.default_root) opt.selected = true;
        sel.appendChild(opt);
      }
    } else {
      sel.appendChild(el("option", { value: "", text: "(\u4F7F\u7528\u9ED8\u8BA4\u76EE\u5F55)" }));
    }
    $("packUrlInput").value = prefillUrl;
    $("packInstallStatus").textContent = "";
    renderCatalogResults(packsOverview?.catalog || []);
    dlg.showModal();
  }
  function renderCatalogResults(entries) {
    const box = $("packCatalogResults");
    box.replaceChildren();
    if (!entries.length) {
      box.appendChild(el("div", { class: "muted small", text: "\u65E0\u5339\u914D\u76EE\u5F55\u9879\u3002" }));
      return;
    }
    for (const e of entries) {
      box.appendChild(el("div", { class: "seg-item mono" }, [
        el("div", { class: "pack-card-head" }, [
          el("strong", { text: `${e.vendor}::${e.name} @ ${e.version}` }),
          el("button", {
            type: "button",
            class: "btn btn-primary btn-xs",
            text: "\u4E0B\u8F7D\u5B89\u88C5",
            onclick: () => installPackFromUrl(e.url)
          })
        ]),
        el("div", { class: "muted small", text: e.description || e.url })
      ]));
    }
  }
  async function installPackFromUrl(url) {
    const trimmed = url.trim();
    if (!trimmed) {
      $("packInstallStatus").textContent = "\u8BF7\u8F93\u5165 HTTPS .pack \u4E0B\u8F7D\u5730\u5740\u3002";
      return;
    }
    const pack_root = $("packInstallRoot").value || void 0;
    $("packInstallStatus").textContent = `\u6B63\u5728\u4E0B\u8F7D\u5E76\u5B89\u88C5: ${trimmed} \u2026`;
    const { json } = await api("/api/packs/install", {
      method: "POST",
      body: JSON.stringify({ source: "url", url: trimmed, pack_root })
    });
    if (!json.ok) {
      $("packInstallStatus").textContent = `\u5B89\u88C5\u5931\u8D25: ${json.error?.message || "error"}`;
      logEvent(`Pack install failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    const p = json.data;
    $("packInstallStatus").textContent = `\u5DF2\u5B89\u88C5 ${p.vendor}::${p.name}@${p.version} (SVD:${p.svd_count} FLM:${p.flm_count})`;
    logEvent(`Installed pack ${p.vendor}::${p.name}@${p.version}`, "ok");
    await loadPacks();
  }
  async function installLocalPack() {
    const { json: pick } = await api("/api/dialog/open", {
      method: "POST",
      body: JSON.stringify({ kind: "pack", initial_dir: state.project?.base_dir || void 0 })
    });
    if (!pick.ok || pick.data?.cancelled || !pick.data?.path) return;
    const pack_root = $("packInstallRoot").value || void 0;
    $("packInstallStatus").textContent = `\u6B63\u5728\u5B89\u88C5\u672C\u5730\u5305: ${pick.data.path} \u2026`;
    const { json } = await api("/api/packs/install", {
      method: "POST",
      body: JSON.stringify({ source: "local", local_path: pick.data.path, pack_root })
    });
    if (!json.ok) {
      $("packInstallStatus").textContent = `\u5B89\u88C5\u5931\u8D25: ${json.error?.message || "error"}`;
      logEvent(`Local pack install failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    const p = json.data;
    $("packInstallStatus").textContent = `\u5DF2\u5B89\u88C5 ${p.vendor}::${p.name}@${p.version}`;
    logEvent(`Installed local pack ${p.vendor}::${p.name}@${p.version}`, "ok");
    await loadPacks();
  }
  async function uninstallPack(p) {
    if (!window.confirm(`\u786E\u5B9A\u5378\u8F7D ${p.vendor}::${p.name}@${p.version}\uFF1F`)) return;
    const { json } = await api("/api/packs/uninstall", {
      method: "POST",
      body: JSON.stringify({
        pack_root: p.root,
        vendor: p.vendor,
        name: p.name,
        version: p.version
      })
    });
    if (!json.ok) {
      logEvent(`Pack uninstall failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    logEvent(`Uninstalled pack ${p.vendor}::${p.name}@${p.version}`, "ok");
    await loadPacks();
  }
  async function searchPackCatalog() {
    const query = $("packCatalogQuery").value.trim();
    const online = $("packSearchOnlineChk").checked;
    $("packInstallStatus").textContent = online ? "\u6B63\u5728\u8054\u7F51\u68C0\u7D22 index.pidx\u2026" : "\u6B63\u5728\u7B5B\u9009\u76EE\u5F55\u2026";
    const { json } = await api("/api/packs/search", {
      method: "POST",
      body: JSON.stringify({ query, online })
    });
    if (!json.ok) {
      $("packInstallStatus").textContent = `\u68C0\u7D22\u5931\u8D25: ${json.error?.message || "error"}`;
      return;
    }
    renderCatalogResults(json.data?.entries || []);
    $("packInstallStatus").textContent = json.data?.online_error ? `\u8054\u7F51\u5931\u8D25\uFF0C\u5DF2\u56DE\u9000\u5185\u7F6E\u76EE\u5F55: ${json.data.online_error}` : `\u627E\u5230 ${(json.data?.entries || []).length} \u9879`;
  }
  function initPacksEvents() {
    $("openPackInstallBtn")?.addEventListener("click", () => openPackInstallDialog(""));
    $("refreshPacksBtn")?.addEventListener("click", loadPacks);
    $("packFilterInput")?.addEventListener("input", renderPacks);
    $("packInstallUrlBtn")?.addEventListener("click", () => {
      installPackFromUrl($("packUrlInput").value);
    });
    $("packInstallLocalBtn")?.addEventListener("click", installLocalPack);
    $("packSearchBtn")?.addEventListener("click", searchPackCatalog);
    $("packCatalogQuery")?.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        searchPackCatalog();
      }
    });
  }

  // src/project/cubemx.ts
  var lastStatus = null;
  var activeSnapshotId = null;
  function setStagePill(id, status, text) {
    const pill = document.getElementById(id);
    if (!pill) return;
    pill.className = `cubemx-stage-pill is-${status}`;
    pill.textContent = text;
  }
  function setMsg(text, isError = false) {
    const box = document.getElementById("cubemxMsg");
    if (!box) return;
    if (!text) {
      box.hidden = true;
      box.textContent = "";
      return;
    }
    box.hidden = false;
    box.textContent = text;
    box.className = isError ? "meta-box small sev-error" : "meta-box small";
  }
  function renderIocSummary(summary) {
    const box = document.getElementById("cubemxIocSummary");
    if (!box) return;
    box.replaceChildren();
    if (!summary) {
      box.appendChild(el("div", { class: "muted small", text: "\u672A\u9009\u62E9\u6216\u65E0\u6CD5\u89E3\u6790 .ioc \u6587\u4EF6\u3002" }));
      return;
    }
    const metaRows = [
      ["MCU", `${summary.mcu_name || "unknown"}${summary.package ? ` (${summary.package})` : ""}`],
      ["CubeMX", summary.cube_version || "unknown"],
      ["FW Package", summary.firmware_package || "unknown"],
      ["Toolchain", summary.toolchain || "unknown"]
    ];
    for (const [k, v] of metaRows) {
      box.appendChild(el("div", { class: "small" }, [
        el("span", { class: "muted", text: `${k}: ` }),
        el("span", { class: "mono", text: v })
      ]));
    }
    if (Array.isArray(summary.peripherals) && summary.peripherals.length > 0) {
      box.appendChild(el("div", { class: "small", style: "margin-top:4px;" }, [
        el("span", { class: "muted", text: "\u5916\u8BBE: " }),
        el("span", { class: "mono", text: summary.peripherals.join(", ") })
      ]));
    }
    if (Array.isArray(summary.gpio_pins) && summary.gpio_pins.length > 0) {
      const pinText = summary.gpio_pins.slice(0, 12).map((p) => `${p.pin}${p.label ? `(${p.label})` : ""}`).join(", ");
      box.appendChild(el("div", { class: "small", style: "margin-top:2px;" }, [
        el("span", { class: "muted", text: `GPIO (${summary.gpio_pins.length}): ` }),
        el("span", { class: "mono", text: pinText + (summary.gpio_pins.length > 12 ? " \u2026" : "") })
      ]));
    }
  }
  function renderSnapshots(snapshots) {
    const list = document.getElementById("cubemxSnapshotList");
    if (!list) return;
    list.replaceChildren();
    if (!Array.isArray(snapshots) || snapshots.length === 0) {
      list.appendChild(el("div", { class: "muted small", text: "\u6682\u65E0\u5FEB\u7167\u3002\u6253\u5F00 CubeMX \u6216\u751F\u6210\u524D\u4F1A\u81EA\u52A8\u521B\u5EFA\u53EF\u6062\u590D\u526F\u672C\uFF08\u542B\u672A\u8DDF\u8E2A\u6587\u4EF6\uFF09\u3002" }));
      return;
    }
    if (!activeSnapshotId || !snapshots.some((s) => s.snapshot_id === activeSnapshotId)) {
      activeSnapshotId = snapshots[0].snapshot_id;
    }
    for (const s of snapshots) {
      const ts = new Date(s.created_at_ms).toLocaleString();
      const isActive = s.snapshot_id === activeSnapshotId;
      const row = el("div", { class: isActive ? "cubemx-snap-row is-active" : "cubemx-snap-row" }, [
        el("div", { class: "cubemx-snap-meta" }, [
          el("span", { class: "mono small", text: s.snapshot_id }),
          el("span", { class: "muted small", text: `${ts} \xB7 ${s.file_count} \u6587\u4EF6` })
        ]),
        el("span", { class: "header-actions" }, [
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "\u5DEE\u5F02",
            onclick: () => {
              activeSnapshotId = s.snapshot_id;
              renderSnapshots(snapshots);
              void runCubeMxDiff(s.snapshot_id);
            }
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs btn-danger",
            text: "\u6062\u590D",
            onclick: () => void runCubeMxRestore(s.snapshot_id)
          })
        ])
      ]);
      list.appendChild(row);
    }
  }
  function renderDiff(diff) {
    const box = document.getElementById("cubemxDiffBox");
    if (!box) return;
    box.replaceChildren();
    if (!diff) {
      box.hidden = true;
      return;
    }
    const added = diff.added || [];
    const modified = diff.modified || [];
    const deleted = diff.deleted || [];
    const hints = diff.init_hints || [];
    box.hidden = false;
    box.appendChild(el("div", { class: "small", style: "margin-bottom:4px;font-weight:600;" }, [
      el("span", { text: `\u53D8\u66F4\u6E05\u5355 (+${added.length} / ~${modified.length} / -${deleted.length})` })
    ]));
    if (added.length === 0 && modified.length === 0 && deleted.length === 0) {
      box.appendChild(el("div", { class: "muted small", text: "\u76F8\u5BF9\u5FEB\u7167\u65E0\u6587\u4EF6\u53D8\u66F4\u3002" }));
      return;
    }
    const addSection = (title, cls, items2, clickable) => {
      if (!items2.length) return;
      box.appendChild(el("div", { class: `small ${cls}`, text: `${title} (${items2.length}):` }));
      for (const it of items2.slice(0, 40)) {
        if (clickable) {
          box.appendChild(el("button", {
            type: "button",
            class: "cubemx-diff-link mono small",
            text: it.rel_path,
            onclick: () => {
              $("cubemxDialog")?.close();
              void openEditorFile(it.abs_path, 1, null, true);
            }
          }));
        } else {
          box.appendChild(el("div", { class: "mono small muted", text: it.rel_path }));
        }
      }
    };
    addSection("\u65B0\u589E", "sev-ok", added, true);
    addSection("\u4FEE\u6539", "sev-warning", modified, true);
    addSection("\u5220\u9664", "sev-error", deleted, false);
    if (hints.length > 0) {
      box.appendChild(el("div", { class: "small", style: "margin-top:6px;font-weight:600;", text: "\u5B9A\u4F4D\u751F\u6210\u4EE3\u7801 (GPIO / MX_*_Init):" }));
      for (const h of hints.slice(0, 15)) {
        box.appendChild(el("button", {
          type: "button",
          class: "cubemx-diff-link mono small",
          text: `${h.rel_path}:${h.line}  ${h.symbol}`,
          title: h.preview,
          onclick: () => {
            $("cubemxDialog")?.close();
            void openEditorFile(h.abs_path, h.line, null, true);
          }
        }));
      }
    }
  }
  function renderUnsavedWarning() {
    const box = document.getElementById("cubemxUnsavedBox");
    const projPath = state.project?.project_path || "";
    if (!box || !projPath) return;
    const dirtyTabs = state.openTabs.filter((t2) => t2.kind !== "scope" && t2.dirty && isTabInBuildProject(t2.path, projPath));
    if (dirtyTabs.length === 0) {
      box.hidden = true;
      return;
    }
    box.hidden = false;
    box.replaceChildren(
      el("span", { class: "small", text: `\u68C0\u6D4B\u5230 ${dirtyTabs.length} \u4E2A\u672A\u4FDD\u5B58\u6587\u4EF6\uFF0C\u5EFA\u8BAE\u751F\u6210\u524D\u5148\u4FDD\u5B58\u3002` }),
      el("button", {
        type: "button",
        class: "btn btn-xs",
        text: "\u4FDD\u5B58\u5168\u90E8",
        onclick: async () => {
          await saveAllDirtyTabs((tab) => isTabInBuildProject(tab.path, projPath));
          renderUnsavedWarning();
        }
      })
    );
  }
  function renderToolStatus(data) {
    const box = document.getElementById("cubemxToolStatus");
    if (!box) return;
    box.replaceChildren();
    const tool = data?.cubemx_tool;
    if (tool?.found) {
      box.appendChild(el("div", { class: "small" }, [
        el("span", { class: "sev-ok", text: "\u25CF STM32CubeMX: " }),
        el("span", { class: "mono", text: tool.path || "" })
      ]));
      box.appendChild(el("div", { class: "muted small", text: tool.note || "" }));
    } else {
      box.appendChild(el("div", { class: "small sev-warning", text: "\u25CB \u672A\u68C0\u6D4B\u5230\u672C\u673A STM32CubeMX\uFF0C\u4ECD\u53EF\u6B63\u5E38\u6253\u5F00\u548C\u6784\u5EFA\u5DF2\u6709\u6E90\u7801\u3002" }));
    }
    if (data?.is_csolution) {
      const ct = data.csolution_tools || {};
      const statusParts = [
        `csolution=${ct.csolution ? "OK" : "MISSING"}`,
        `cbuild=${ct.cbuild ? "OK" : "MISSING"}`,
        `cbridge=${ct.cbridge ? "OK" : "MISSING"}`
      ];
      box.appendChild(el("div", { class: "small mono muted", style: "margin-top:4px;", text: `CMSIS-Toolbox: ${statusParts.join(" \xB7 ")}` }));
      const mp = state.project?.missing_packs || [];
      if (mp.length > 0) {
        box.appendChild(el("div", {
          class: "small sev-error",
          style: "margin-top:2px;",
          text: `\u7F3A\u5931 Pack: ${mp.map((p) => `${p.vendor}::${p.name}${p.version ? `@${p.version}` : ""}`).join(", ")}`
        }));
      }
    }
  }
  async function refreshCubeMxStatus() {
    const projPath = state.project?.project_path;
    if (!projPath) return;
    const target = state.activeTarget?.name || void 0;
    const boundIoc = getSavedIocBinding(projPath, target);
    const exeInput = document.getElementById("cubemxExeInput");
    const { json } = await api("/api/project/cubemx/status", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        target,
        bound_ioc: boundIoc || void 0,
        cubemx_path: exeInput?.value.trim() || void 0
      })
    });
    if (!json.ok) {
      setMsg(`\u83B7\u53D6 CubeMX \u72B6\u6001\u5931\u8D25: ${json.error?.message || "unknown"}`, true);
      return;
    }
    lastStatus = json.data;
    const sel = document.getElementById("cubemxIocSelect");
    if (sel) {
      sel.replaceChildren();
      const list = [...json.data.ioc_candidates || []];
      if (json.data.selected_ioc && !list.some((p) => normalizePathKey(p) === normalizePathKey(json.data.selected_ioc))) {
        list.unshift(json.data.selected_ioc);
      }
      if (list.length === 0) {
        sel.appendChild(el("option", { value: "", text: "(\u672A\u53D1\u73B0 .ioc \u6587\u4EF6\uFF0C\u53EF\u70B9\u51FB\u6D4F\u89C8)" }));
      } else {
        for (const p of list) {
          const name = p.split(/[\\/]/).pop() || p;
          sel.appendChild(el("option", { value: p, text: name, title: p }));
        }
        if (json.data.selected_ioc) sel.value = json.data.selected_ioc;
      }
    }
    const genBtn = document.getElementById("cubemxCsolutionGenBtn");
    if (genBtn) genBtn.hidden = !json.data.is_csolution;
    renderToolStatus(json.data);
    renderIocSummary(json.data.ioc_summary);
    renderSnapshots(json.data.snapshots || []);
    renderUnsavedWarning();
  }
  function selectedIocPath() {
    const sel = document.getElementById("cubemxIocSelect");
    return sel?.value.trim() || "";
  }
  function autoSnapshotEnabled() {
    const chk = document.getElementById("cubemxAutoSnapChk");
    return chk ? chk.checked : true;
  }
  function applyRefreshedProject(project) {
    if (!project) return;
    const curName = state.activeTarget?.name;
    state.project = project;
    state.activeTarget = (project.targets || []).find((t2) => t2.name === curName) || project.targets?.[0] || null;
    renderProjectTree();
    indexCppProject(true);
  }
  async function runCubeMxOpen(mode) {
    const projPath = state.project?.project_path;
    if (!projPath) return;
    const iocPath = selectedIocPath();
    if (mode === "gui" && !iocPath) {
      setMsg("\u8BF7\u5148\u9009\u62E9\u6216\u6D4F\u89C8\u4E00\u4E2A .ioc \u6587\u4EF6\u3002", true);
      return;
    }
    const exeInput = document.getElementById("cubemxExeInput");
    setMsg(mode === "gui" ? "\u6B63\u5728\u521B\u5EFA\u5FEB\u7167\u5E76\u542F\u52A8 STM32CubeMX\u2026" : "\u6B63\u5728\u8FD0\u884C csolution run -g CubeMX\u2026");
    const { json } = await api("/api/project/cubemx/open", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        target: state.activeTarget?.name || void 0,
        ioc_path: iocPath || void 0,
        cubemx_path: exeInput?.value.trim() || void 0,
        create_snapshot: autoSnapshotEnabled(),
        mode
      })
    });
    if (!json.ok) {
      setMsg(json.error?.message || "\u542F\u52A8\u5931\u8D25", true);
      return;
    }
    if (json.data?.snapshot?.snapshot_id) {
      activeSnapshotId = json.data.snapshot.snapshot_id;
    }
    if (mode === "csolution_generator") {
      const gr = json.data?.generator_result;
      setStagePill("cubemxStageGen", gr?.succeeded ? "ok" : "err", gr?.succeeded ? "\u751F\u6210: \u5B8C\u6210" : "\u751F\u6210: \u5931\u8D25");
      setMsg(gr?.log?.slice(0, 400) || (gr?.succeeded ? "CubeMX Generator \u6267\u884C\u5B8C\u6210\u3002" : "CubeMX Generator \u5931\u8D25\u3002"), !gr?.succeeded);
    } else {
      setMsg(`\u5DF2\u542F\u52A8 STM32CubeMX (PID ${json.data?.pid ?? "?"})\u3002\u4FDD\u5B58\u751F\u6210\u540E\u70B9\u51FB\u201C\u68C0\u67E5\u53D8\u66F4\u5E76\u5237\u65B0\u5DE5\u7A0B\u201D\u3002`);
      logEvent(`Launched STM32CubeMX for ${iocPath} (PID ${json.data?.pid ?? "?"})`, "ok");
    }
    await refreshCubeMxStatus();
  }
  async function runCubeMxGenerate(mode) {
    const projPath = state.project?.project_path;
    if (!projPath) return;
    const iocPath = selectedIocPath();
    if (mode === "cli" && !iocPath) {
      setMsg("\u8BF7\u5148\u9009\u62E9\u6216\u6D4F\u89C8\u4E00\u4E2A .ioc \u6587\u4EF6\u3002", true);
      return;
    }
    const exeInput = document.getElementById("cubemxExeInput");
    setStagePill("cubemxStageGen", "warn", "\u751F\u6210: \u8FDB\u884C\u4E2D");
    setStagePill("cubemxStageImport", "idle", "\u5BFC\u5165: \u7B49\u5F85");
    setStagePill("cubemxStageBuild", "idle", "\u7F16\u8BD1: \u7B49\u5F85");
    setMsg("\u6B63\u5728\u5907\u4EFD\u5FEB\u7167\u5E76\u6267\u884C\u4EE3\u7801\u751F\u6210\u2026");
    const { json } = await api("/api/project/cubemx/generate", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        target: state.activeTarget?.name || void 0,
        ioc_path: iocPath || void 0,
        cubemx_path: exeInput?.value.trim() || void 0,
        create_snapshot: autoSnapshotEnabled(),
        mode
      })
    });
    if (!json.ok) {
      setStagePill("cubemxStageGen", "err", "\u751F\u6210: \u5931\u8D25");
      setMsg(json.error?.message || "\u4EE3\u7801\u751F\u6210\u5931\u8D25", true);
      return;
    }
    const d = json.data || {};
    if (d.snapshot?.snapshot_id) activeSnapshotId = d.snapshot.snapshot_id;
    setStagePill("cubemxStageGen", d.generate?.ok ? "ok" : "err", d.generate?.ok ? "\u751F\u6210: \u6210\u529F" : "\u751F\u6210: \u5931\u8D25");
    setStagePill("cubemxStageImport", d.import?.ok ? "ok" : "err", d.import?.ok ? "\u5BFC\u5165: \u6210\u529F" : "\u5BFC\u5165: \u5931\u8D25");
    if (d.import?.project) applyRefreshedProject(d.import.project);
    if (d.diff) renderDiff(d.diff);
    void checkExternalChanges();
    setMsg(
      d.generate?.ok ? `${d.generate.summary || "\u751F\u6210\u5B8C\u6210"}\u3002\u53EF\u70B9\u51FB\u201C\u539F\u6784\u5EFA\u94FE\u7F16\u8BD1\u9A8C\u8BC1\u201D\u3002` : `\u751F\u6210\u5931\u8D25: ${d.generate?.summary || "\u8BF7\u68C0\u67E5\u65E5\u5FD7"}${d.generate?.log ? `
${d.generate.log.slice(0, 300)}` : ""}`,
      !d.generate?.ok
    );
    await refreshCubeMxStatus();
  }
  async function runCubeMxDiff(snapshotId) {
    const projPath = state.project?.project_path;
    const sid = snapshotId || activeSnapshotId;
    if (!projPath || !sid) {
      setMsg("\u6682\u65E0\u53EF\u6BD4\u8F83\u7684\u5FEB\u7167\u3002", true);
      return;
    }
    const { json } = await api("/api/project/cubemx/diff", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        snapshot_id: sid,
        target: state.activeTarget?.name || void 0
      })
    });
    if (!json.ok) {
      setMsg(`\u5DEE\u5F02\u68C0\u67E5\u5931\u8D25: ${json.error?.message || "unknown"}`, true);
      return;
    }
    renderDiff(json.data?.diff);
    if (json.data?.project) {
      applyRefreshedProject(json.data.project);
      setStagePill("cubemxStageImport", "ok", "\u5BFC\u5165: \u5DF2\u5237\u65B0");
    }
    void checkExternalChanges();
    setMsg("\u5DF2\u5237\u65B0\u5DE5\u7A0B\u6811\u3001C/C++ \u7D22\u5F15\u5E76\u68C0\u6D4B\u5916\u90E8\u53D8\u66F4\u3002");
  }
  async function runCubeMxRestore(snapshotId) {
    const projPath = state.project?.project_path;
    if (!projPath) return;
    if (!window.confirm(`\u786E\u5B9A\u6062\u590D\u5230\u5FEB\u7167 ${snapshotId}\uFF1F
\u5C06\u8FD8\u539F\u5DF2\u4FEE\u6539/\u5220\u9664\u7684\u6587\u4EF6\uFF08\u542B\u672A\u8DDF\u8E2A\u6587\u4EF6\uFF09\uFF0C\u5E76\u5220\u9664\u5FEB\u7167\u540E\u65B0\u589E\u7684\u6587\u4EF6\u3002`)) {
      return;
    }
    const { json } = await api("/api/project/cubemx/restore", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        snapshot_id: snapshotId,
        target: state.activeTarget?.name || void 0
      })
    });
    if (!json.ok) {
      setMsg(`\u6062\u590D\u5FEB\u7167\u5931\u8D25: ${json.error?.message || "unknown"}`, true);
      return;
    }
    const rep = json.data?.restore;
    if (json.data?.project) applyRefreshedProject(json.data.project);
    for (const tab of state.openTabs) {
      if (tab.kind !== "scope" && isTabInBuildProject(tab.path, projPath)) {
        void reloadTabFromDisk(tab);
      }
    }
    const diffBox = document.getElementById("cubemxDiffBox");
    if (diffBox) diffBox.hidden = true;
    setMsg(`\u5DF2\u6062\u590D ${rep?.restored_count ?? 0} \u4E2A\u6587\u4EF6\uFF0C\u79FB\u9664 ${rep?.removed_added_count ?? 0} \u4E2A\u65B0\u589E\u6587\u4EF6\u3002`);
    logEvent(`Restored CubeMX snapshot ${snapshotId}`, "ok");
    await refreshCubeMxStatus();
  }
  async function openCubeMxDialog() {
    if (!state.project?.project_path) {
      logEvent("\u8BF7\u5148\u6253\u5F00\u4E00\u4E2A\u5DE5\u7A0B\u3002", "error");
      return;
    }
    setMsg("");
    setStagePill("cubemxStageGen", "idle", "\u751F\u6210: \u2014");
    setStagePill("cubemxStageImport", "idle", "\u5BFC\u5165: \u2014");
    setStagePill("cubemxStageBuild", "idle", "\u7F16\u8BD1: \u2014");
    const diffBox = document.getElementById("cubemxDiffBox");
    if (diffBox) diffBox.hidden = true;
    $("cubemxDialog")?.showModal();
    await refreshCubeMxStatus();
  }
  function initCubeMxEvents() {
    document.getElementById("cubemxBtn")?.addEventListener("click", () => void openCubeMxDialog());
    document.getElementById("cubemxIocSelect")?.addEventListener("change", () => {
      const projPath = state.project?.project_path;
      const ioc = selectedIocPath();
      if (projPath) {
        setSavedIocBinding(projPath, state.activeTarget?.name, ioc);
      }
      void refreshCubeMxStatus();
    });
    document.getElementById("cubemxBrowseIocBtn")?.addEventListener("click", async () => {
      const { json } = await api("/api/dialog/open", {
        method: "POST",
        body: JSON.stringify({
          kind: "ioc",
          initial_dir: lastStatus?.project_root || state.project?.base_dir || void 0
        })
      });
      if (!json.ok || json.data?.cancelled || !json.data?.path) return;
      const projPath = state.project?.project_path;
      if (projPath) {
        setSavedIocBinding(projPath, state.activeTarget?.name, json.data.path);
      }
      await refreshCubeMxStatus();
    });
    document.getElementById("cubemxOpenGuiBtn")?.addEventListener("click", () => void runCubeMxOpen("gui"));
    document.getElementById("cubemxCliGenBtn")?.addEventListener("click", () => void runCubeMxGenerate("cli"));
    document.getElementById("cubemxCsolutionGenBtn")?.addEventListener("click", () => void runCubeMxGenerate("csolution_generator"));
    document.getElementById("cubemxCheckDiffBtn")?.addEventListener("click", () => void runCubeMxDiff());
    document.getElementById("cubemxBuildBtn")?.addEventListener("click", () => {
      $("cubemxDialog")?.close();
      void requestBuild(false, "build");
    });
    document.getElementById("cubemxRefreshBtn")?.addEventListener("click", () => void refreshCubeMxStatus());
    document.getElementById("cubemxCloseBtn")?.addEventListener("click", () => {
      $("cubemxDialog")?.close();
    });
  }

  // src/project/project.ts
  function isKeilProject() {
    return Boolean(state.project?.project_path?.toLowerCase?.().endsWith(".uvprojx"));
  }
  function applyUpdatedProject(updated) {
    if (!updated) return;
    const curName = state.activeTarget?.name;
    state.project = updated;
    state.activeTarget = (updated.targets || []).find((t2) => t2.name === curName) || updated.targets?.[0] || null;
    renderProjectTree();
    indexCppProject(true);
  }
  var pendingTreeAction = null;
  var expandedGroups = /* @__PURE__ */ new Set();
  function setTreeActionError(msg) {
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
  async function withUvprojxSaving(fn) {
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
  function openTreeModal(title, bodyNodes, okLabel, danger, onConfirm) {
    const dlg = $("treeActionDialog");
    if (!dlg) return;
    $("tree-action-title").textContent = title;
    const body = $("treeActionBody");
    body.replaceChildren(...bodyNodes);
    setTreeActionError(null);
    const okBtn = $("treeActionOkBtn");
    okBtn.textContent = okLabel;
    okBtn.disabled = false;
    okBtn.className = danger ? "btn btn-danger" : "btn btn-primary";
    const cancelBtn = $("treeActionCancelBtn");
    if (danger) cancelBtn.setAttribute("autofocus", "");
    else cancelBtn.removeAttribute("autofocus");
    pendingTreeAction = onConfirm;
    dlg.showModal();
    const focusEl = body.querySelector("[autofocus]");
    if (focusEl && !danger) window.setTimeout(() => focusEl.focus(), 0);
  }
  function showTreeContextMenu(anchorEl, x, y, items2) {
    const menu = $("treeContextMenu");
    const inner = $("treeContextMenuInner");
    const ctxAnchor = $("treeCtxAnchor");
    if (!menu || !inner) return;
    inner.replaceChildren();
    for (const it of items2) {
      if (it.sep) {
        inner.appendChild(el("hr", { "aria-hidden": "true" }));
        continue;
      }
      inner.appendChild(el("button", {
        type: "button",
        text: it.label,
        style: it.danger ? "color: var(--err);" : void 0,
        onclick: () => {
          try {
            menu.hidePopover?.();
          } catch {
          }
          it.run();
        }
      }));
    }
    const useAnchorPos = typeof CSS !== "undefined" && CSS.supports?.("anchor-name: --a");
    if (anchorEl && useAnchorPos) {
      menu.style.removeProperty("left");
      menu.style.removeProperty("top");
      try {
        menu.showPopover?.({ source: anchorEl });
        return;
      } catch {
      }
    }
    if (ctxAnchor && useAnchorPos) {
      ctxAnchor.style.left = `${x}px`;
      ctxAnchor.style.top = `${y}px`;
      menu.style.removeProperty("left");
      menu.style.removeProperty("top");
      try {
        menu.showPopover?.({ source: ctxAnchor });
        return;
      } catch {
      }
    }
    menu.style.left = `${Math.min(x, window.innerWidth - 200)}px`;
    menu.style.top = `${Math.min(y, window.innerHeight - 220)}px`;
    try {
      menu.showPopover?.();
    } catch {
    }
  }
  function openAddGroupDialog() {
    if (!isKeilProject() || !state.activeTarget) {
      logEvent("\u4EC5\u652F\u6301\u5411 Keil .uvprojx \u5DE5\u7A0B\u6DFB\u52A0 Group\u3002", "error");
      return;
    }
    const input = el("input", { type: "text", class: "mono", placeholder: "\u4F8B\u5982 Drivers \u6216 BSP", autofocus: "" });
    openTreeModal("\u65B0\u5EFA Group", [el("label", {}, ["Group \u540D\u79F0", input])], "\u521B\u5EFA", false, async () => {
      const group_name = input.value.trim();
      if (!group_name) return "\u8BF7\u8F93\u5165 Group \u540D\u79F0\u3002";
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/add", {
        method: "POST",
        body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, group_name })
      }));
      if (!json.ok) {
        const msg = json.error?.message || "error";
        logEvent(`Add group failed: ${msg}`, "error");
        return msg;
      }
      expandedGroups.add(group_name);
      applyUpdatedProject(json.data?.project);
      logEvent(`Added group '${group_name}'`, "ok");
    });
  }
  function openRenameGroupDialog(oldName) {
    const input = el("input", { type: "text", class: "mono", value: oldName, autofocus: "" });
    openTreeModal(`\u91CD\u547D\u540D Group: ${oldName}`, [el("label", {}, ["\u65B0 Group \u540D\u79F0", input])], "\u91CD\u547D\u540D", false, async () => {
      const new_name = input.value.trim();
      if (!new_name || new_name === oldName) return;
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/rename", {
        method: "POST",
        body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, old_name: oldName, new_name })
      }));
      if (!json.ok) {
        const msg = json.error?.message || "error";
        logEvent(`Rename group failed: ${msg}`, "error");
        return msg;
      }
      expandedGroups.delete(oldName);
      expandedGroups.add(new_name);
      applyUpdatedProject(json.data?.project);
      logEvent(`Renamed group '${oldName}' -> '${new_name}'`, "ok");
    });
  }
  function openDeleteGroupDialog(groupName, fileCount) {
    const note = el("div", {
      class: "meta-box small",
      text: fileCount > 0 ? `\u786E\u5B9A\u4ECE .uvprojx \u5220\u9664 Group "${groupName}"\uFF1F\u5176\u4E2D ${fileCount} \u4E2A\u6587\u4EF6\u5F15\u7528\u5C06\u4E00\u5E76\u79FB\u9664\uFF08\u4E0D\u4F1A\u5220\u9664\u78C1\u76D8\u6587\u4EF6\uFF09\u3002` : `\u786E\u5B9A\u4ECE .uvprojx \u5220\u9664\u7A7A Group "${groupName}"\uFF1F`
    });
    openTreeModal("\u5220\u9664 Group", [note], "\u786E\u8BA4\u5220\u9664", true, async () => {
      const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/delete", {
        method: "POST",
        body: JSON.stringify({ project_path: state.project.project_path, target: state.activeTarget.name, group_name: groupName })
      }));
      if (!json.ok) {
        const msg = json.error?.message || "error";
        logEvent(`Delete group failed: ${msg}`, "error");
        return msg;
      }
      expandedGroups.delete(groupName);
      applyUpdatedProject(json.data?.project);
      logEvent(`Deleted group '${groupName}'`, "ok");
    });
  }
  function getAllGroupNames() {
    const t2 = state.activeTarget;
    if (!t2) return [];
    const names = new Set(t2.groups || []);
    for (const f of t2.files || []) if (f.group) names.add(f.group);
    return Array.from(names);
  }
  function inferGroupDefaultDir(groupName) {
    const files = (state.activeTarget?.files || []).filter((f) => f.group === groupName && f.path);
    for (const f of files) {
      const p = String(f.path).replace(/\//g, "\\");
      const idx = p.lastIndexOf("\\");
      if (idx > 0) return p.slice(0, idx);
    }
    return ".";
  }
  function combineNewFilePath(dirRaw, nameRaw, extRaw, useExt) {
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
  function openNewFileDialog() {
    if (!state.project?.base_dir) {
      logEvent("\u8BF7\u5148\u6253\u5F00\u4E00\u4E2A\u5DE5\u7A0B\u3002", "error");
      return;
    }
    openAddFileDialog(void 0, true, true);
  }
  function openAddFileDialog(defaultGroup, createOnDisk = true, allowStandalone = false) {
    const keil = isKeilProject() && Boolean(state.activeTarget);
    if (!keil && !allowStandalone) {
      logEvent("\u4EC5\u652F\u6301\u5411 Keil .uvprojx \u5DE5\u7A0B\u6DFB\u52A0\u6587\u4EF6\u3002", "error");
      return;
    }
    const groups = keil ? getAllGroupNames() : [];
    if (keil && !groups.length && !allowStandalone) {
      logEvent("\u5DE5\u7A0B\u6682\u65E0 Group\uFF0C\u8BF7\u5148\u65B0\u5EFA\u4E00\u4E2A Group\u3002", "error");
      openAddGroupDialog();
      return;
    }
    const gSel = el("select", {});
    if (keil) {
      for (const g of groups) {
        const opt = el("option", { value: g, text: g });
        if (defaultGroup === g) opt.selected = true;
        gSel.appendChild(opt);
      }
      if (allowStandalone) {
        gSel.appendChild(el("option", { value: "", text: "\u4EC5\u521B\u5EFA\u78C1\u76D8\u6587\u4EF6\uFF08\u4E0D\u52A0\u5165\u5DE5\u7A0B\u6811\uFF09" }));
        if (!groups.length) gSel.value = "";
      }
    }
    let dirEditedManually = false;
    const dirInput = el("input", {
      type: "text",
      class: "mono",
      value: keil && gSel.value ? inferGroupDefaultDir(gSel.value) : ".",
      placeholder: "\u76F8\u5BF9\u4E8E\u5DE5\u7A0B\u76EE\u5F55\uFF0C\u5982 ..\\App \u6216 ."
    });
    dirInput.addEventListener("input", () => {
      dirEditedManually = true;
      updatePreview();
    });
    const nameInput = el("input", {
      type: "text",
      class: "mono",
      placeholder: createOnDisk ? "\u4F8B\u5982 motor_ctrl \u6216 readme.txt" : "\u9009\u62E9\u6216\u8F93\u5165\u5DF2\u6709\u6587\u4EF6\u8DEF\u5F84",
      autofocus: ""
    });
    const extInput = el("input", {
      type: "text",
      class: "mono",
      list: "newFileExtList",
      value: ".c",
      placeholder: "\u7559\u7A7A\u6216\u81EA\u5B9A\u4E49"
    });
    const previewEl = el("div", { class: "small muted mono", text: "\u8DEF\u5F84\u9884\u89C8: \u2014" });
    const createChk = el("input", { type: "checkbox" });
    createChk.checked = createOnDisk;
    const extLabel = el("label", {}, ["\u540E\u7F00 (\u53EF\u81EA\u5B9A\u4E49)", extInput]);
    extLabel.hidden = !createOnDisk;
    const updatePreview = () => {
      const useExt = createChk.checked && !extLabel.hidden;
      const combined = combineNewFilePath(dirInput.value, nameInput.value, extInput.value, useExt);
      previewEl.textContent = combined ? `\u8DEF\u5F84\u9884\u89C8: ${combined}` : "\u8DEF\u5F84\u9884\u89C8: \u2014";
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
      text: "\u6D4F\u89C8\u5DF2\u6709\u6587\u4EF6\u2026",
      onclick: async () => {
        const { json } = await api("/api/dialog/open", {
          method: "POST",
          body: JSON.stringify({ kind: "file", initial_dir: state.project?.base_dir || void 0 })
        });
        if (json.ok && !json.data?.cancelled && json.data?.path) {
          nameInput.value = json.data.path;
          createChk.checked = false;
          extLabel.hidden = true;
          updatePreview();
        }
      }
    });
    const nodes = [];
    if (keil) nodes.push(el("label", {}, ["\u6240\u5C5E Group", gSel]));
    nodes.push(
      el("label", {}, ["\u76EE\u6807\u76EE\u5F55", dirInput]),
      el("div", { class: "new-file-name-row" }, [
        el("label", {}, ["\u6587\u4EF6\u540D", nameInput]),
        extLabel
      ]),
      previewEl,
      el("div", { class: "opt-row-inline" }, [
        el("label", { class: "inline-check small" }, [createChk, "\u82E5\u78C1\u76D8\u4E0D\u5B58\u5728\u5219\u81EA\u52A8\u521B\u5EFA\u7A7A\u6587\u4EF6"]),
        browseBtn
      ])
    );
    openTreeModal(
      createOnDisk ? "\u65B0\u5EFA\u6587\u4EF6" : "\u6DFB\u52A0\u5DF2\u6709\u6587\u4EF6\u5230\u5DE5\u7A0B",
      nodes,
      createOnDisk ? "\u521B\u5EFA\u5E76\u6253\u5F00" : "\u6DFB\u52A0",
      false,
      async () => {
        const file_path = combineNewFilePath(dirInput.value, nameInput.value, extInput.value, createChk.checked && !extLabel.hidden);
        if (!file_path) return "\u8BF7\u8F93\u5165\u6587\u4EF6\u540D\u3002";
        const group_name = keil ? gSel.value : "";
        if (keil && group_name) {
          const { json: json2 } = await withUvprojxSaving(() => api("/api/project/tree/file/add", {
            method: "POST",
            body: JSON.stringify({
              project_path: state.project.project_path,
              target: state.activeTarget.name,
              group_name,
              file_path,
              create_on_disk: createChk.checked,
              content: ""
            })
          }));
          if (!json2.ok) {
            const msg = json2.error?.message || "\u6DFB\u52A0\u6587\u4EF6\u5931\u8D25";
            logEvent(`Add file failed: ${msg}`, "error");
            return msg;
          }
          expandedGroups.add(group_name);
          applyUpdatedProject(json2.data?.project);
          logEvent(`Created file '${file_path}' in '${group_name}'`, "ok");
          if (json2.data?.added_path) {
            await openEditorFile(json2.data.added_path, 1, null, true);
            getMonacoEditor()?.focus();
          }
          return;
        }
        const isAbs = /^[a-zA-Z]:[\\/]/.test(file_path) || file_path.startsWith("\\\\");
        const fullPath = isAbs ? file_path : `${state.project.base_dir}\\${file_path.replace(/\//g, "\\")}`;
        const { json } = await api("/api/project/file/create", {
          method: "POST",
          body: JSON.stringify({ path: fullPath, content: "" })
        });
        if (!json.ok) {
          const msg = json.error?.message || "\u521B\u5EFA\u6587\u4EF6\u5931\u8D25";
          logEvent(`Create failed: ${msg}`, "error");
          return msg;
        }
        logEvent(`Created empty file '${json.data.path}'`, "ok");
        await openEditorFile(json.data.path, 1, null, true);
        getMonacoEditor()?.focus();
        indexCppProject(true);
      }
    );
  }
  function openRenameFileDialog(f) {
    const baseName = f.path.split(/[\\/]/).pop() || f.path;
    const nameInput = el("input", { type: "text", class: "mono", value: baseName, autofocus: "" });
    const diskChk = el("input", { type: "checkbox" });
    diskChk.checked = true;
    openTreeModal(
      `\u91CD\u547D\u540D\u6587\u4EF6: ${baseName}`,
      [
        el("label", {}, ["\u65B0\u6587\u4EF6\u540D", nameInput]),
        el("label", { class: "inline-check small" }, [diskChk, "\u540C\u65F6\u91CD\u547D\u540D\u78C1\u76D8\u6587\u4EF6"])
      ],
      "\u91CD\u547D\u540D",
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
            rename_on_disk: diskChk.checked
          })
        }));
        if (!json.ok) {
          const msg = json.error?.message || "error";
          logEvent(`Rename file failed: ${msg}`, "error");
          return msg;
        }
        const oldKey = normalizePathKey(json.data?.old_path || f.resolved_path);
        const tab = state.openTabs.find((t2) => normalizePathKey(t2.path) === oldKey);
        if (tab && json.data?.new_path) {
          const wasActive = state.activeTabPath === tab.path;
          disposeTabModel(tab);
          tab.path = json.data.new_path;
          tab.name = new_name;
          if (window.monaco?.editor) {
            tab.model = window.monaco.editor.createModel(tab.content, void 0, pathToMonacoUri(tab.path));
          }
          if (wasActive) state.activeTabPath = tab.path;
          renderEditorTabs();
          syncEditorView(null);
        }
        applyUpdatedProject(json.data?.project);
        logEvent(`Renamed '${baseName}' -> '${new_name}'`, "ok");
      }
    );
  }
  function openMoveFileDialog(f) {
    const groups = getAllGroupNames().filter((g) => g !== f.group);
    if (!groups.length) {
      logEvent("\u6CA1\u6709\u5176\u4ED6\u53EF\u79FB\u52A8\u7684\u76EE\u6807 Group\u3002", "error");
      return;
    }
    const sel = el("select", { autofocus: "" });
    for (const g of groups) sel.appendChild(el("option", { value: g, text: g }));
    openTreeModal(
      `\u79FB\u52A8\u6587\u4EF6\u5230\u5176\u4ED6 Group`,
      [
        el("div", { class: "small muted mono", text: `${f.group} / ${f.path}` }),
        el("label", {}, ["\u76EE\u6807 Group", sel])
      ],
      "\u79FB\u52A8",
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
            file_path: f.resolved_path || f.path
          })
        }));
        if (!json.ok) {
          const msg = json.error?.message || "error";
          logEvent(`Move file failed: ${msg}`, "error");
          return msg;
        }
        expandedGroups.add(to_group);
        applyUpdatedProject(json.data?.project);
        logEvent(`Moved '${f.path}' to '${to_group}'`, "ok");
      }
    );
  }
  function openRemoveFileDialog(f) {
    const diskChk = el("input", { type: "checkbox" });
    diskChk.checked = false;
    openTreeModal(
      "\u4ECE\u5DE5\u7A0B\u79FB\u9664\u6587\u4EF6",
      [
        el("div", { class: "meta-box small", text: `\u786E\u5B9A\u4ECE Group "${f.group}" \u79FB\u9664 "${f.path}"\uFF1F` }),
        el("label", { class: "inline-check small" }, [diskChk, "\u540C\u65F6\u6C38\u4E45\u5220\u9664\u78C1\u76D8\u4E0A\u7684\u6587\u4EF6"])
      ],
      "\u786E\u8BA4\u79FB\u9664",
      true,
      async () => {
        const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/remove", {
          method: "POST",
          body: JSON.stringify({
            project_path: state.project.project_path,
            target: state.activeTarget.name,
            group_name: f.group,
            file_path: f.resolved_path || f.path,
            delete_from_disk: diskChk.checked
          })
        }));
        if (!json.ok) {
          const msg = json.error?.message || "error";
          logEvent(`Remove file failed: ${msg}`, "error");
          return msg;
        }
        if (diskChk.checked && json.data?.removed_path) {
          const key = normalizePathKey(json.data.removed_path);
          const tab = state.openTabs.find((t2) => normalizePathKey(t2.path) === key);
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
      }
    );
  }
  async function toggleFileExcluded(f) {
    const { json } = await withUvprojxSaving(() => api("/api/project/tree/file/toggle_exclude", {
      method: "POST",
      body: JSON.stringify({
        project_path: state.project.project_path,
        target: state.activeTarget.name,
        group_name: f.group,
        file_path: f.resolved_path || f.path,
        excluded: !f.excluded
      })
    }));
    if (!json.ok) {
      logEvent(`Toggle exclude failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    applyUpdatedProject(json.data?.project);
    logEvent(`${!f.excluded ? "Excluded" : "Included"} '${f.path}' in build`, "ok");
  }
  async function toggleGroupExcluded(groupName, excluded) {
    const { json } = await withUvprojxSaving(() => api("/api/project/tree/group/toggle_exclude", {
      method: "POST",
      body: JSON.stringify({
        project_path: state.project.project_path,
        target: state.activeTarget.name,
        group_name: groupName,
        excluded
      })
    }));
    if (!json.ok) {
      logEvent(`Toggle group exclude failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    applyUpdatedProject(json.data?.project);
    logEvent(`${excluded ? "Excluded" : "Included"} group '${groupName}' in build`, "ok");
  }
  function makeExcludeSvgIcon(excluded) {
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
  function initTreeEvents() {
    $("treeAddGroupBtn")?.addEventListener("click", openAddGroupDialog);
    $("treeAddFileBtn")?.addEventListener("click", () => openAddFileDialog(void 0, true));
    const dlg = $("treeActionDialog");
    const form = document.getElementById("treeActionForm");
    form?.addEventListener("submit", async (e) => {
      const submitter = e.submitter;
      if (submitter?.value === "cancel") return;
      e.preventDefault();
      const fn = pendingTreeAction;
      if (!fn || !dlg) return;
      const okBtn = $("treeActionOkBtn");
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
  var inspectProjectInFlight = false;
  var targetSwitchInFlight = false;
  function confirmNewlyDirtyTabs(confirmedDirtyContent, phaseHint) {
    const newlyDirty = state.openTabs.filter((t2) => t2.dirty && confirmedDirtyContent.get(t2.path) !== t2.content);
    if (newlyDirty.length === 0) return true;
    const names = newlyDirty.slice(0, 3).map((t2) => t2.name).join("\u3001");
    const suffix = newlyDirty.length > 3 ? ` \u7B49 ${newlyDirty.length} \u4E2A\u6587\u4EF6` : "";
    if (!window.confirm(`${phaseHint}\u4EE5\u4E0B\u6587\u4EF6\u4EA7\u751F\u4E86\u65B0\u7684\u672A\u4FDD\u5B58\u4FEE\u6539\uFF1A${names}${suffix}\u3002
\u7EE7\u7EED\u5207\u6362\u5C06\u4E22\u5F03\u8FD9\u4E9B\u4FEE\u6539\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F`)) {
      return false;
    }
    for (const t2 of newlyDirty) {
      confirmedDirtyContent.set(t2.path, t2.content);
    }
    return true;
  }
  function syncTargetArtifactState() {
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
      $("symCount").textContent = "\u5C1A\u672A\u52A0\u8F7D ELF/AXF";
      syncFirmwareMatchUi();
    }
  }
  async function switchActiveTarget(nextTargetName) {
    const tSel = $("targetSelect");
    const prevTarget = state.activeTarget;
    const prevName = prevTarget?.name || "";
    if (!state.project || nextTargetName === prevName) return true;
    if (targetSwitchInFlight || inspectProjectInFlight) {
      if (tSel) tSel.value = prevName;
      logEvent("\u5DE5\u7A0B\u6216 Target \u5207\u6362\u6B63\u5728\u8FDB\u884C\u4E2D\uFF0C\u8BF7\u7A0D\u5019\u3002", "info");
      return false;
    }
    targetSwitchInFlight = true;
    try {
      const nextTarget = (state.project.targets || []).find((t2) => t2.name === nextTargetName) || null;
      if (state.activeSession) {
        if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u8C03\u8BD5\u4F1A\u8BDD\uFF0C\u5207\u6362 Target \u5C06\u65AD\u5F00\u5F53\u524D\u8C03\u8BD5\u8FDE\u63A5\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) {
          if (tSel) tSel.value = prevName;
          return false;
        }
        const closed = await stopDebugSessionForSwitch();
        if (!closed) {
          if (tSel) tSel.value = prevName;
          logEvent("\u5DF2\u4E2D\u6B62\u5207\u6362 Target\uFF1A\u672A\u80FD\u786E\u8BA4\u5173\u95ED\u5F53\u524D\u8C03\u8BD5\u4F1A\u8BDD\u3002", "error");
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
  var projectLoadHideTimer = 0;
  function setProjectLoadProgress(percent, label = "") {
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
  async function inspectProject(path, target) {
    if (!path.trim()) return;
    if (inspectProjectInFlight) {
      logEvent("\u5DE5\u7A0B\u5207\u6362\u6B63\u5728\u8FDB\u884C\u4E2D\uFF0C\u8BF7\u7A0D\u5019\u3002", "info");
      return;
    }
    inspectProjectInFlight = true;
    try {
      const prevPath = state.project?.project_path || "";
      const isSwitching = Boolean(prevPath) && normalizeProjectKey(prevPath) !== normalizeProjectKey(path);
      const isSameProjectTargetSwitch = !isSwitching && Boolean(prevPath && target && state.activeTarget?.name && target !== state.activeTarget.name);
      const confirmedDirtyContent = /* @__PURE__ */ new Map();
      let confirmedDebugClose = false;
      let confirmedBuildCancel = false;
      if (isSwitching) {
        const dirtyTabs = state.openTabs.filter((t2) => t2.dirty);
        if (dirtyTabs.length > 0) {
          const names = dirtyTabs.slice(0, 3).map((t2) => t2.name).join("\u3001");
          const suffix = dirtyTabs.length > 3 ? ` \u7B49 ${dirtyTabs.length} \u4E2A\u6587\u4EF6` : "";
          if (!window.confirm(`\u4EE5\u4E0B\u6587\u4EF6\u6709\u672A\u4FDD\u5B58\u4FEE\u6539\uFF1A${names}${suffix}\u3002
\u5207\u6362\u5DE5\u7A0B\u5C06\u4E22\u5F03\u672A\u4FDD\u5B58\u4FEE\u6539\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F`)) {
            return;
          }
          for (const t2 of dirtyTabs) {
            confirmedDirtyContent.set(t2.path, t2.content);
          }
        }
        if (state.activeSession) {
          if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u8C03\u8BD5\u4F1A\u8BDD\uFF0C\u5207\u6362\u5DE5\u7A0B\u5C06\u65AD\u5F00\u5F53\u524D\u8C03\u8BD5\u8FDE\u63A5\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) {
            return;
          }
          confirmedDebugClose = true;
        }
        if (state.isBuilding) {
          if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u6784\u5EFA\u4EFB\u52A1\uFF0C\u5207\u6362\u5DE5\u7A0B\u5C06\u53D6\u6D88\u6784\u5EFA\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) {
            return;
          }
          confirmedBuildCancel = true;
        }
      } else if (isSameProjectTargetSwitch && state.activeSession) {
        if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u8C03\u8BD5\u4F1A\u8BDD\uFF0C\u5207\u6362 Target \u5C06\u65AD\u5F00\u5F53\u524D\u8C03\u8BD5\u8FDE\u63A5\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) {
          return;
        }
        confirmedDebugClose = true;
      }
      const saved = getSavedWorkspace(path);
      setProjectLoadProgress(15, "\u6B63\u5728\u89E3\u6790\u5DE5\u7A0B\u914D\u7F6E\u2026");
      logEvent(`Inspecting project: ${path}`);
      const { json } = await api("/api/project/inspect", {
        method: "POST",
        body: JSON.stringify({ path: path.trim(), target: target || void 0 })
      });
      if (!json.ok) {
        setProjectLoadProgress(null);
        logEvent(`Inspect failed: ${json.error?.message || "unknown"}`, "error");
        return;
      }
      if (isSwitching) {
        if (!confirmNewlyDirtyTabs(confirmedDirtyContent, "\u5728\u5207\u6362\u5DE5\u7A0B\u7B49\u5F85\u671F\u95F4\uFF0C")) return;
        if (state.isBuilding && !confirmedBuildCancel) {
          if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u6784\u5EFA\u4EFB\u52A1\uFF0C\u5207\u6362\u5DE5\u7A0B\u5C06\u53D6\u6D88\u6784\u5EFA\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) return;
          confirmedBuildCancel = true;
        }
        if (state.activeSession && !confirmedDebugClose) {
          if (!window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u8C03\u8BD5\u4F1A\u8BDD\uFF0C\u5207\u6362\u5DE5\u7A0B\u5C06\u65AD\u5F00\u5F53\u524D\u8C03\u8BD5\u8FDE\u63A5\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) return;
          confirmedDebugClose = true;
        }
        await saveWorkspaceMemoryNow();
        if (state.isBuilding) {
          await cancelActiveBuild();
        }
        if (state.activeSession) {
          const closed = await stopDebugSessionForSwitch();
          if (!closed) {
            logEvent("\u5DF2\u4E2D\u6B62\u5207\u6362\u5DE5\u7A0B\uFF1A\u672A\u80FD\u786E\u8BA4\u5173\u95ED\u5F53\u524D\u8C03\u8BD5\u4F1A\u8BDD\u3002", "error");
            return;
          }
        }
        if (!confirmNewlyDirtyTabs(confirmedDirtyContent, "\u5728\u65AD\u5F00\u4F1A\u8BDD/\u505C\u6B62\u6784\u5EFA\u671F\u95F4\uFF0C")) return;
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
        if (!confirmedDebugClose && !window.confirm("\u5F53\u524D\u6709\u6D3B\u52A8\u8C03\u8BD5\u4F1A\u8BDD\uFF0C\u5207\u6362 Target \u5C06\u65AD\u5F00\u5F53\u524D\u8C03\u8BD5\u8FDE\u63A5\uFF0C\u786E\u5B9A\u7EE7\u7EED\uFF1F")) {
          return;
        }
        const closed = await stopDebugSessionForSwitch();
        if (!closed) {
          logEvent("\u5DF2\u4E2D\u6B62\u5207\u6362 Target\uFF1A\u672A\u80FD\u786E\u8BA4\u5173\u95ED\u5F53\u524D\u8C03\u8BD5\u4F1A\u8BDD\u3002", "error");
          return;
        }
      }
      setProjectLoadProgress(45, "\u6B63\u5728\u5237\u65B0\u5DE5\u7A0B\u6811\u4E0E\u76EE\u6807\u914D\u7F6E\u2026");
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
      const tSel = $("targetSelect");
      tSel.replaceChildren();
      const targets = state.project.targets || [];
      targets.forEach((t2) => tSel.appendChild(el("option", { value: t2.name, text: t2.name })));
      const preferredTarget = !target && saved?.activeTarget ? targets.find((t2) => t2.name === saved.activeTarget) : targets.find((t2) => target && t2.name === target);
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
      setProjectLoadProgress(70, "\u6B63\u5728\u52A0\u8F7D\u7B26\u53F7\u4E0E\u5185\u5B58\u5206\u5E03\u2026");
      syncTargetArtifactState();
      await refreshMemoryUsage();
      setProjectLoadProgress(90, "\u6B63\u5728\u6062\u590D\u5DE5\u4F5C\u533A\u2026");
      const shouldRestore = isSwitching || !prevPath && state.openTabs.length === 0 && state.watch1.length === 0 && state.watch2.length === 0;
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
          }
        });
      }
      scheduleSaveWorkspaceMemory();
      setProjectLoadProgress(100, "\u5DE5\u7A0B\u52A0\u8F7D\u5B8C\u6210");
      projectLoadHideTimer = window.setTimeout(() => setProjectLoadProgress(null), 280);
      logEvent(`Loaded ${state.project.targets?.length || 0} target(s).`, "ok");
      indexCppProject(false);
      lspClient.connect(state.project.project_path, state.activeTarget?.name);
    } finally {
      inspectProjectInFlight = false;
      if (!projectLoadHideTimer) setProjectLoadProgress(null);
    }
  }
  async function indexCppProject(force) {
    const projPath = state.project?.project_path;
    if (!projPath) return;
    const { json } = await api("/api/lang/index", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        target: state.activeTarget?.name || void 0,
        force: Boolean(force)
      })
    });
    if (json.ok && json.data) {
      state.langIndexed = true;
      logEvent(`C/C++ index ready: ${json.data.file_count} files, ${json.data.symbol_count} symbols.`, "ok");
    }
  }
  function renderProjectTree() {
    const meta = $("targetMeta");
    const tree = $("projectTree");
    tree.replaceChildren();
    const t2 = state.activeTarget;
    const keil = isKeilProject();
    if ($("treeAddGroupBtn")) $("treeAddGroupBtn").disabled = !keil;
    if ($("treeAddFileBtn")) $("treeAddFileBtn").disabled = !keil;
    if ($("openMigrateBtn")) $("openMigrateBtn").disabled = !keil;
    if (!t2) {
      meta.textContent = "\u672A\u627E\u5230\u76EE\u6807\u3002";
      return;
    }
    const kindLabel = state.project?.kind === "cmsis_solution" ? "CMSIS Solution" : state.project?.kind === "native_cmake" ? "CMake" : "Keil5";
    const metaNodes = [
      el("div", { text: `${kindLabel} \xB7 Device: ${t2.device || "unknown"}${t2.compiler ? ` \xB7 ${t2.compiler}` : ""}` }),
      el("div", { text: `Files: ${t2.files?.length || 0} \xB7 Defines: ${t2.defines?.length || 0}` })
    ];
    const iocs = state.project?.ioc_candidates || [];
    if (iocs.length > 0) {
      const firstIocName = iocs[0].split(/[\\/]/).pop() || iocs[0];
      metaNodes.push(el("button", {
        type: "button",
        class: "meta-ioc-link mono",
        text: `CubeMX: ${firstIocName}${iocs.length > 1 ? ` (+${iocs.length - 1})` : ""}`,
        title: iocs.join("\n"),
        onclick: () => void openCubeMxDialog()
      }));
    }
    const missingPacks = state.project?.missing_packs || [];
    if (missingPacks.length > 0) {
      metaNodes.push(el("div", {
        class: "small sev-error",
        text: `\u7F3A\u5931 Pack: ${missingPacks.map((p) => `${p.vendor}::${p.name}`).join(", ")}`
      }));
    }
    const missingTools = state.project?.missing_tools || [];
    if (missingTools.length > 0) {
      metaNodes.push(el("div", {
        class: "small sev-warning",
        text: `\u7F3A\u5931\u5DE5\u5177: ${missingTools.join(", ")}`
      }));
    }
    meta.replaceChildren(...metaNodes);
    const groups = /* @__PURE__ */ new Map();
    for (const g of t2.groups || []) {
      if (g && !groups.has(g)) groups.set(g, []);
    }
    for (const f of t2.files || []) {
      if (!groups.has(f.group)) groups.set(f.group, []);
      groups.get(f.group).push(f);
    }
    for (const [gName, files] of groups.entries()) {
      const det = el("details", { class: "tree-group" });
      if (expandedGroups.has(gName) || groups.size <= 3) det.open = true;
      const groupTitle = `${gName} (${files.length})`;
      const labelSpan = el("span", { class: "tree-group-label", text: groupTitle, title: groupTitle });
      let folderIconEl = createFolderIcon(gName, det.open);
      const summary = el("summary", { title: groupTitle }, [
        folderIconEl,
        labelSpan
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
      const groupExcluded = (t2.excluded_groups || []).some(
        (eg) => eg.toLowerCase() === gName.toLowerCase()
      );
      const groupMenuItems = () => [
        { label: "\u65B0\u5EFA/\u6DFB\u52A0\u6587\u4EF6\u2026", run: () => openAddFileDialog(gName, true) },
        { label: "\u6DFB\u52A0\u5DF2\u6709\u6587\u4EF6\u2026", run: () => openAddFileDialog(gName, false) },
        { label: "", sep: true, run: () => {
        } },
        {
          label: groupExcluded ? "\u6062\u590D Group \u53C2\u4E0E\u7F16\u8BD1" : "\u6392\u9664\u6574\u4E2A Group \u7F16\u8BD1",
          run: () => void toggleGroupExcluded(gName, !groupExcluded)
        },
        { label: "\u91CD\u547D\u540D Group\u2026", run: () => openRenameGroupDialog(gName) },
        { label: "\u5220\u9664 Group\u2026", danger: true, run: () => openDeleteGroupDialog(gName, files.length) }
      ];
      if (keil) {
        const gExBtn = el("button", {
          type: "button",
          class: groupExcluded ? "tree-act-btn tree-act-include" : "tree-act-btn tree-act-exclude",
          title: groupExcluded ? "\u6062\u590D Group \u53C2\u4E0E\u7F16\u8BD1 (Include in Build)" : "\u6392\u9664\u6574\u4E2A Group \u7F16\u8BD1 (Exclude from Build)",
          "aria-label": groupExcluded ? `\u6062\u590D Group ${gName} \u7F16\u8BD1` : `\u6392\u9664 Group ${gName} \u7F16\u8BD1`,
          onclick: (e) => {
            e.preventDefault();
            e.stopPropagation();
            void toggleGroupExcluded(gName, !groupExcluded);
          }
        }, [makeExcludeSvgIcon(groupExcluded)]);
        const moreBtn = el("button", {
          type: "button",
          class: "tree-more-btn",
          text: "\u22EF",
          "aria-label": `${gName} Group \u64CD\u4F5C`,
          onclick: (e) => {
            e.preventDefault();
            e.stopPropagation();
            showTreeContextMenu(moreBtn, e.clientX, e.clientY, groupMenuItems());
          }
        });
        summary.addEventListener("contextmenu", (e) => {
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
          createFileIcon(base)
        ]);
        const fBtn = el("button", {
          type: "button",
          class: f.excluded ? "tree-file excluded" : "tree-file",
          title: f.resolved_path,
          onclick: () => openEditorFile(f.resolved_path, null, null)
        }, [
          iconWrap,
          el("span", { class: "tree-file-name", text: base })
        ]);
        if (keil) {
          const fileMenuItems = () => [
            { label: "\u6253\u5F00\u6587\u4EF6", run: () => openEditorFile(f.resolved_path, null, null) },
            { label: "", sep: true, run: () => {
            } },
            { label: "\u91CD\u547D\u540D\u2026", run: () => openRenameFileDialog(f) },
            { label: "\u79FB\u52A8\u5230\u5176\u4ED6 Group\u2026", run: () => openMoveFileDialog(f) },
            { label: "\u7F16\u8F91\u7F16\u8BD1\u9009\u9879 (Options for File)\u2026", run: () => void openFileOptionsDialog(f) },
            { label: f.excluded ? "\u6062\u590D\u53C2\u4E0E\u7F16\u8BD1" : "\u6392\u9664\u7F16\u8BD1 (Exclude)", run: () => toggleFileExcluded(f) },
            { label: "", sep: true, run: () => {
            } },
            { label: "\u4ECE\u5DE5\u7A0B\u79FB\u9664\u2026", danger: true, run: () => openRemoveFileDialog(f) }
          ];
          const fExBtn = el("button", {
            type: "button",
            class: f.excluded ? "tree-act-btn tree-act-include" : "tree-act-btn tree-act-exclude",
            title: f.excluded ? "\u6062\u590D\u53C2\u4E0E\u7F16\u8BD1 (Include in Build)" : "\u6392\u9664\u7F16\u8BD1 (Exclude from Build)",
            "aria-label": f.excluded ? `\u6062\u590D ${base} \u7F16\u8BD1` : `\u6392\u9664 ${base} \u7F16\u8BD1`,
            onclick: (e) => {
              e.preventDefault();
              e.stopPropagation();
              void toggleFileExcluded(f);
            }
          }, [makeExcludeSvgIcon(Boolean(f.excluded))]);
          const fMore = el("button", {
            type: "button",
            class: "tree-more-btn",
            text: "\u22EF",
            "aria-label": `${base} \u6587\u4EF6\u64CD\u4F5C`,
            onclick: (e) => {
              e.preventDefault();
              e.stopPropagation();
              showTreeContextMenu(fMore, e.clientX, e.clientY, fileMenuItems());
            }
          });
          fBtn.addEventListener("contextmenu", (e) => {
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
  async function refreshMemoryUsage() {
    const box = $("memoryUsageBox");
    const projPath = state.project?.project_path || "";
    const target = state.activeTarget?.name || void 0;
    if (!projPath && !state.elfPath && !state.lastBuildLog) {
      box.hidden = true;
      return;
    }
    const { json } = await api("/api/project/memory", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath || void 0,
        target,
        elf_path: state.elfPath || void 0,
        raw_log: state.lastBuildLog || void 0
      })
    });
    if (!json.ok || !json.data || json.data.source === "none") {
      box.hidden = true;
      return;
    }
    const m = json.data;
    box.hidden = false;
    $("memSourceTag").textContent = m.source === "keil_program_size" ? "Keil Map" : "ELF";
    const barClass = (pct) => pct >= 90 ? "err" : pct >= 75 ? "warn" : "ok";
    const fPct = m.flash_total_bytes > 0 ? Math.min(100, m.flash_percent) : 0;
    const rPct = m.ram_total_bytes > 0 ? Math.min(100, m.ram_percent) : 0;
    const flashText = m.flash_total_bytes > 0 ? `${fmtBytes(m.flash_used_bytes)} / ${fmtBytes(m.flash_total_bytes)} (${m.flash_percent.toFixed(1)}%)` : fmtBytes(m.flash_used_bytes);
    $("memFlashText").textContent = flashText;
    $("memFlashText").title = flashText;
    $("memFlashBar").className = `mem-bar-fill ${barClass(m.flash_percent)}`;
    $("memFlashBar").style.width = `${fPct.toFixed(1)}%`;
    const ramText = m.ram_total_bytes > 0 ? `${fmtBytes(m.ram_used_bytes)} / ${fmtBytes(m.ram_total_bytes)} (${m.ram_percent.toFixed(1)}%)` : fmtBytes(m.ram_used_bytes);
    $("memRamText").textContent = ramText;
    $("memRamText").title = ramText;
    $("memRamBar").className = `mem-bar-fill ${barClass(m.ram_percent)}`;
    $("memRamBar").style.width = `${rPct.toFixed(1)}%`;
    const breakdownText = m.code_bytes != null ? `Code:${fmtBytes(m.code_bytes)} RO:${fmtBytes(m.ro_data_bytes)} RW:${fmtBytes(m.rw_data_bytes)} ZI:${fmtBytes(m.zi_data_bytes)}` : "";
    $("memBreakdown").textContent = breakdownText;
    $("memBreakdown").title = breakdownText;
  }
  async function openNativeDialog(kind = "project") {
    const initial_dir = state.project?.base_dir || void 0;
    const { json } = await api("/api/dialog/open", {
      method: "POST",
      body: JSON.stringify({ kind, initial_dir })
    });
    if (!json.ok || json.data?.cancelled || !json.data?.path) return;
    const chosen = json.data.path;
    const lower = chosen.toLowerCase();
    const isProjFile = kind === "project" || lower.endsWith(".uvprojx") || lower.endsWith("\\cmakepresets.json") || lower.endsWith("/cmakepresets.json") || lower.endsWith("\\cmakelists.txt") || lower.endsWith("/cmakelists.txt");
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
  async function generateCompileCommands() {
    const path = state.project?.project_path;
    if (!path) return;
    const { json } = await api("/api/lang/compile_commands", {
      method: "POST",
      body: JSON.stringify({ project_path: path, target: state.activeTarget?.name || void 0 })
    });
    if (json.ok) {
      logEvent(`Generated compile_commands.json (${json.data.entries} entries) at ${json.data.path}`, "ok");
    } else {
      logEvent(`compile_commands failed: ${json.error?.message || "error"}`, "error");
    }
  }
  async function loadActiveTargetOptionsSilent() {
    const projPath = state.project?.project_path;
    if (!projPath || !projPath.toLowerCase().endsWith(".uvprojx")) return;
    const { json } = await api("/api/project/options/get", {
      method: "POST",
      body: JSON.stringify({ path: projPath, target: state.activeTarget?.name || void 0 })
    });
    if (json.ok && json.data) {
      state.targetOptions = json.data;
    }
  }
  async function showFlashPlan() {
    const eff = resolveEffectiveRunConfig();
    const elf = eff.elf_path;
    const probe = eff.probe_serial || "sim-plan";
    const chip = eff.chip || "STM32H723VGTx";
    if (!elf) {
      $("flashPlanBody").textContent = "\u672A\u627E\u5230 ELF/AXF \u4EA7\u7269\u3002\u8BF7\u5148\u6784\u5EFA\u6216\u6253\u5F00\u542B\u4EA7\u7269\u7684\u5DE5\u7A0B\u3002";
      $("flashPlanDialog").showModal();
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
        flm_path: eff.flash_flm || void 0,
        ram_start: eff.ram_start,
        ram_size: eff.ram_size,
        dbgconf_path: eff.flash_dbgconf || void 0,
        dbgconf_stop_on_error: eff.flash_dbgconf_stop,
        protocol: eff.protocol,
        speed_khz: eff.flash_clock_khz
      })
    });
    if (!json.ok) {
      $("flashPlanBody").textContent = `\u8BA1\u5212\u751F\u6210\u5931\u8D25: ${json.error?.message || "unknown"}`;
    } else {
      $("flashPlanBody").textContent = JSON.stringify(json.data, null, 2);
    }
    $("flashPlanDialog").showModal();
  }
  var flashingInFlight = false;
  async function executeFlashDownload(skipConfirm = false) {
    if (flashingInFlight) return;
    if (!state.targetOptions && state.project?.project_path?.toLowerCase().endsWith(".uvprojx")) {
      await loadActiveTargetOptionsSilent();
    }
    if (!state.availableProbes.length) {
      await refreshProbeDropdowns();
    }
    const eff = resolveEffectiveRunConfig();
    const isUvprojx = Boolean(state.project?.project_path?.toLowerCase().endsWith(".uvprojx"));
    const dlBtn = $("flashDownloadBtn");
    if (eff.flash_backend === "uv4" && isUvprojx) {
      const project_path = state.project.project_path;
      const target = state.activeTarget?.name || void 0;
      const probe_serial = eff.probe_serial || void 0;
      if (!skipConfirm && !window.confirm(`\u786E\u8BA4\u901A\u8FC7 Keil UV4 \u70E7\u5F55\u76EE\u6807\uFF1F
\u5DE5\u7A0B: ${project_path}
Target: ${target || "default"}`)) {
        logEvent("UV4 flash cancelled by user.", "info");
        return;
      }
      flashingInFlight = true;
      if (dlBtn) dlBtn.disabled = true;
      try {
        openOutputPanel();
        appendOutputLine(`[${tsNow()}] *** Keil UV4 -f Download started: ${project_path} (target=${target || "default"}) ***`);
        $("buildOutputStatus").textContent = "UV4 Flashing\u2026";
        const prog = createOutputAsciiProgress("UV4", true);
        let ok = false;
        let summary = "";
        try {
          const { json } = await api("/api/flash/uv4", {
            method: "POST",
            body: JSON.stringify({ project_path, target, probe_serial, confirm: true })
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
      logEvent("\u7F3A\u5C11\u63A2\u9488\u3001\u82AF\u7247\u6216 ELF \u8DEF\u5F84\uFF0C\u8BF7\u5728\u76EE\u6807\u9009\u9879 -> Utilities \u4E2D\u914D\u7F6E\u3002", "error");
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
      flm_path: eff.flash_flm || void 0,
      ram_start: eff.ram_start,
      ram_size: eff.ram_size,
      dbgconf_path: eff.flash_dbgconf || void 0,
      dbgconf_stop_on_error: eff.flash_dbgconf_stop,
      protocol: eff.protocol,
      speed_khz: eff.flash_clock_khz || 5e3,
      confirm: true
    };
    if (!skipConfirm && !window.confirm(`\u786E\u8BA4\u70E7\u5F55\u56FA\u4EF6\u5230\u8BBE\u5907\uFF1F
\u56FA\u4EF6: ${eff.elf_path}
\u82AF\u7247: ${eff.chip}
\u63A2\u9488: ${eff.probe_serial}`)) {
      logEvent("Flash download cancelled by user.", "info");
      return;
    }
    flashingInFlight = true;
    if (dlBtn) dlBtn.disabled = true;
    try {
      openOutputPanel();
      appendOutputLine(`[${tsNow()}] *** Flash Download started: ${payload.elf_path} -> ${payload.chip} (${payload.probe_serial}, SWD=${payload.speed_khz}kHz, preverify=${payload.preverify}) ***`);
      $("buildOutputStatus").textContent = "Flashing\u2026";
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
        const t2 = r.timings;
        const speedInfo = t2 ? ` \xB7 ${(t2.kb_per_sec || 0).toFixed(1)} KB/s${t2.actual_speed_khz ? ` \xB7 SWD=${t2.actual_speed_khz}kHz` : ""}` : "";
        ok = true;
        summary = `${(r.bytes_written / 1024).toFixed(1)} KB`;
        prog.finish(true, summary);
        appendOutputLine(`*** Flash Download SUCCEEDED: ${r.bytes_written}B, verified=${r.verified}, reset=${r.reset_issued}, ${r.duration_ms}ms${speedInfo} ***`);
        if (t2) {
          appendOutputLine(`  Timings: connect=${t2.connect_ms}ms dbgconf=${t2.dbgconf_ms}ms erase=${t2.erase_ms}ms program=${t2.program_ms}ms verify=${t2.verify_ms}ms reset=${t2.reset_ms}ms`);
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
  function createOutputAsciiProgress(initialLabel, indeterminate = false) {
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
    const formatLine = (bar, pctStr, label, info, tail) => {
      const padded = label.padEnd(8, " ").slice(0, 8);
      return `  [${bar}] ${pctStr}  ${padded} ${info}${tail}`;
    };
    const render = () => {
      if (stopped || !box) return;
      const elapsedSec = ((Date.now() - startedAt) / 1e3).toFixed(1) + "s";
      const spin = SPIN[tick % SPIN.length];
      let bar;
      let pctStr;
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
        const filled = Math.round(p / 100 * BAR_WIDTH);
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
      } finally {
        polling = false;
      }
    }, 120);
    return {
      finish(ok, summaryDetail = "") {
        if (stopped) return;
        stopped = true;
        window.clearInterval(tickTimer);
        window.clearInterval(pollTimer);
        if (!box) return;
        const elapsedSec = ((Date.now() - startedAt) / 1e3).toFixed(1) + "s";
        const bar = ok ? "=".repeat(BAR_WIDTH) : "!".repeat(Math.max(4, Math.round(Math.max(10, percent) / 100 * BAR_WIDTH))).padEnd(BAR_WIDTH, ".");
        const pctStr = ok ? "100%" : "FAIL";
        const label = ok ? "DONE" : "ERROR";
        const info = summaryDetail || detail || "";
        const line = formatLine(bar, pctStr, label, info, `${info ? "  " : ""}${elapsedSec}`);
        box.textContent = baseText + line + "\n";
        box.scrollTop = box.scrollHeight;
      }
    };
  }
  function initFlashDownloadEvents() {
    const planDlg = $("flashPlanDialog");
    planDlg?.addEventListener("close", () => {
      const val = planDlg.returnValue;
      planDlg.returnValue = "";
      if (val === "open_download") executeFlashDownload(true);
    });
  }
  async function openFlashEraseDialog() {
    await refreshProbeDropdowns();
    const eff = resolveEffectiveRunConfig();
    const eraseProbe = $("eraseProbe");
    if (eraseProbe && eff.probe_serial && Array.from(eraseProbe.options).some((o) => o.value === eff.probe_serial)) {
      eraseProbe.value = eff.probe_serial;
    }
    $("eraseChip").value = eff.chip || "STM32H723VGTx";
    $("flashEraseDialog").showModal();
  }
  function initFlashEraseEvents() {
    const dlg = $("flashEraseDialog");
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
      $("buildOutputStatus").textContent = "Erasing\u2026";
      const prog = createOutputAsciiProgress("ERASE", true);
      let ok = false;
      let summary = "";
      try {
        const { json } = await api("/api/flash/erase", {
          method: "POST",
          body: JSON.stringify({ probe_serial, chip, confirm: true })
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

  // src/editor/externalSync.ts
  var savingPaths = /* @__PURE__ */ new Set();
  var checkingExternal = false;
  var trackedProjectConfig = null;
  function markTabSaving(path) {
    savingPaths.add(normalizePathKey(path));
  }
  function unmarkTabSaving(path) {
    savingPaths.delete(normalizePathKey(path));
  }
  function markProjectConfigSaved() {
    trackedProjectConfig = null;
    const banner = document.getElementById("editorDiagBanner");
    if (banner && banner.dataset.kind === "external-project-config") {
      banner.hidden = true;
      delete banner.dataset.kind;
    }
  }
  async function reloadTabFromDisk(tab, preloaded) {
    let content = "";
    let eol = "\n";
    let mtimeMs = null;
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
  async function enterExternalConflict(tab, openDiff) {
    const { json } = await api(`/api/project/file?path=${encodeURIComponent(tab.path)}`);
    if (!json.ok) {
      logEvent(`Cannot read disk version of ${tab.name}: ${json.error?.message || "error"}`, "error");
      return;
    }
    const raw = json.data?.content || "";
    const diskEol = raw.includes("\r\n") ? "\r\n" : "\n";
    const diskContent = raw.replace(/\r\n/g, "\n");
    tab.externalConflict = {
      diskContent,
      diskEol,
      diskMtimeMs: json.data?.mtime_ms ?? null
    };
    tab.externalDeleted = false;
    tab.diffMode = openDiff;
    renderEditorTabs();
    if (state.activeTabPath === tab.path) {
      syncEditorView(null);
    }
  }
  function syncConflictBannerForActiveTab() {
    const banner = document.getElementById("editorDiagBanner");
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    if (tab?.externalConflict) {
      const conflict = tab.externalConflict;
      showDiagBanner(
        `${tab.name} \u5728\u5916\u90E8\u88AB\u4FEE\u6539\uFF0C\u5F53\u524D\u6709\u672A\u4FDD\u5B58\u66F4\u6539`,
        true,
        tab.diffMode ? "\u9000\u51FA\u5BF9\u6BD4" : "\u5BF9\u6BD4\u5DEE\u5F02",
        () => {
          tab.diffMode = !tab.diffMode;
          renderEditorTabs();
          syncEditorView(null);
        },
        [
          {
            label: "\u91C7\u7528\u78C1\u76D8\u7248\u672C",
            onClick: () => {
              void reloadTabFromDisk(tab, {
                content: conflict.diskContent,
                eol: conflict.diskEol,
                mtimeMs: conflict.diskMtimeMs
              });
            }
          },
          {
            label: "\u8986\u76D6\u4FDD\u5B58\u5230\u78C1\u76D8",
            primary: true,
            onClick: () => {
              void saveTab(tab, true).then((ok) => {
                if (ok) {
                  renderEditorTabs();
                  syncEditorView(null);
                }
              });
            }
          }
        ]
      );
      if (banner) banner.dataset.kind = "external-conflict";
      return;
    }
    if (tab?.externalDeleted) {
      showDiagBanner(
        `${tab.name} \u5DF2\u5728\u5916\u90E8\u88AB\u5220\u9664\uFF08\u5185\u5B58\u5185\u5BB9\u4ECD\u4FDD\u7559\uFF09`,
        true,
        "\u91CD\u65B0\u5199\u5165\u78C1\u76D8",
        () => {
          void saveTab(tab, true).then((ok) => {
            if (ok) {
              renderEditorTabs();
              syncEditorView(null);
            }
          });
        }
      );
      if (banner) banner.dataset.kind = "external-conflict";
      return;
    }
    if (banner && banner.dataset.kind === "external-conflict") {
      banner.hidden = true;
      delete banner.dataset.kind;
    }
  }
  async function checkExternalChanges() {
    if (checkingExternal) return;
    const tabCandidates = state.openTabs.filter(
      (t2) => t2.kind !== "scope" && !savingPaths.has(normalizePathKey(t2.path))
    );
    const projectPath = state.project?.project_path?.trim() || "";
    if (!tabCandidates.length && !projectPath) return;
    const paths = tabCandidates.map((t2) => t2.path);
    const projectKey = projectPath ? normalizePathKey(projectPath) : "";
    if (projectPath && !paths.some((p) => normalizePathKey(p) === projectKey)) {
      paths.push(projectPath);
    }
    checkingExternal = true;
    try {
      const { json } = await api("/api/project/files/stat", {
        method: "POST",
        body: JSON.stringify({ paths })
      });
      if (!json.ok || !Array.isArray(json.data?.entries)) return;
      const entryMap = /* @__PURE__ */ new Map();
      for (const entry of json.data.entries) {
        entryMap.set(normalizePathKey(entry.path), entry);
      }
      if (projectPath && !savingPaths.has(projectKey)) {
        const pEntry = entryMap.get(projectKey);
        if (pEntry && !pEntry.denied && pEntry.exists && pEntry.mtime_ms != null) {
          if (!trackedProjectConfig || normalizePathKey(trackedProjectConfig.path) !== projectKey) {
            trackedProjectConfig = {
              path: projectPath,
              mtimeMs: pEntry.mtime_ms,
              notifiedMtimeMs: null
            };
          } else if (trackedProjectConfig.mtimeMs != null && pEntry.mtime_ms !== trackedProjectConfig.mtimeMs && trackedProjectConfig.notifiedMtimeMs !== pEntry.mtime_ms) {
            trackedProjectConfig.notifiedMtimeMs = pEntry.mtime_ms;
            const projName = projectPath.split(/[\\/]/).pop() || projectPath;
            logEvent(`\u5DE5\u7A0B\u914D\u7F6E\u5DF2\u5728\u5916\u90E8\u4FEE\u6539: ${projName}`, "info");
            showDiagBanner(
              `\u5DE5\u7A0B\u914D\u7F6E ${projName} \u5DF2\u5728\u5916\u90E8\u4FEE\u6539`,
              true,
              "\u91CD\u65B0\u52A0\u8F7D\u5DE5\u7A0B",
              () => {
                markProjectConfigSaved();
                void inspectProject(projectPath, state.activeTarget?.name);
              }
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
            logEvent(`\u6587\u4EF6\u5DF2\u5728\u5916\u90E8\u88AB\u5220\u9664\uFF08\u4FDD\u7559\u5185\u5B58\u5185\u5BB9\uFF09: ${tab.name}`, "error");
          }
          continue;
        }
        if (tab.externalDeleted) {
          tab.externalDeleted = false;
          tabsChanged = true;
          if (state.activeTabPath === tab.path) activeBannerNeedsSync = true;
        }
        if (entry.mtime_ms == null || tab.mtimeMs == null || entry.mtime_ms === tab.mtimeMs || tab.externalConflict?.diskMtimeMs === entry.mtime_ms) {
          continue;
        }
        const { json: fileJson } = await api(`/api/project/file?path=${encodeURIComponent(tab.path)}`);
        if (!fileJson.ok) continue;
        const raw = fileJson.data?.content || "";
        const diskEol = raw.includes("\r\n") ? "\r\n" : "\n";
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
            mtimeMs: diskMtimeMs
          });
          if (reloaded) {
            logEvent(`\u5916\u90E8\u5DF2\u66F4\u65B0\u5E76\u81EA\u52A8\u91CD\u8F7D: ${tab.name}`, "info");
            if (state.activeTabPath === tab.path) {
              $("editorDirtyHint").textContent = "\u5DF2\u4ECE\u78C1\u76D8\u81EA\u52A8\u91CD\u8F7D";
            }
          }
          continue;
        }
        const hadConflict = Boolean(tab.externalConflict);
        tab.externalConflict = {
          diskContent: normalized,
          diskEol,
          diskMtimeMs
        };
        tabsChanged = true;
        if (!hadConflict) {
          logEvent(`\u68C0\u6D4B\u5230\u5916\u90E8\u4FEE\u6539\u51B2\u7A81: ${tab.name}`, "error");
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

  // src/editor/tabs.ts
  function getCaretContext() {
    const ed = getMonacoEditor();
    const model = ed?.getModel();
    const pos = ed?.getPosition();
    if (!model || !pos) return { lineNum: 1, lineText: "", symbol: "" };
    const lineText = model.getLineContent(pos.lineNumber) || "";
    const word = model.getWordAtPosition(pos);
    return { lineNum: pos.lineNumber, lineText, symbol: word?.word || "" };
  }
  function jumpToLine(lineNo, colStart, matchLen) {
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    const monacoEditor2 = getMonacoEditor();
    if (!tab || !lineNo || lineNo < 1 || !monacoEditor2 || !window.monaco) return;
    const model = tab.model || monacoEditor2.getModel();
    if (!model) return;
    const line = Math.max(1, Math.min(lineNo, model.getLineCount()));
    const lineLen = model.getLineMaxColumn(line) - 1;
    const col = colStart && colStart > 0 ? Math.min(colStart, lineLen + 1) : 1;
    const endCol = matchLen && matchLen > 0 ? Math.min(col + matchLen, lineLen + 1) : col;
    monacoEditor2.setSelection(new window.monaco.Range(line, col, line, endCol));
    monacoEditor2.revealLineInCenter(line);
    monacoEditor2.focus();
    $("cursorStatus").textContent = `Ln ${line}, Col ${col}`;
  }
  var SCOPE_TAB_PATH = "__studio_scope__";
  function openScopeTab() {
    const monacoEditor2 = getMonacoEditor();
    const cur = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    if (cur && cur.kind !== "scope" && monacoEditor2 && !cur.diffMode && monacoEditor2.getModel() === cur.model) {
      cur.viewState = monacoEditor2.saveViewState();
    }
    let tab = state.openTabs.find((t2) => t2.path === SCOPE_TAB_PATH);
    if (!tab) {
      tab = {
        path: SCOPE_TAB_PATH,
        name: "\u793A\u6CE2\u5668 (Scope)",
        kind: "scope",
        content: "",
        originalContent: "",
        eol: "\n",
        mtimeMs: null,
        dirty: false,
        model: null,
        viewState: null,
        changeDisposable: null
      };
      state.openTabs.push(tab);
    }
    state.activeTabPath = SCOPE_TAB_PATH;
    renderEditorTabs();
    syncEditorView(null);
  }
  function syncEditorView(jumpLine) {
    const host = $("monacoContainer");
    const diffHost = document.getElementById("monacoDiffContainer");
    const empty = $("editorEmptyState");
    const shell = document.querySelector(".editor-shell");
    const scopeWb = document.getElementById("scopeWorkbench");
    const monacoEditor2 = getMonacoEditor();
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    if (tab?.kind === "scope") {
      closeConflictDiffEditor();
      if (host) host.hidden = true;
      if (diffHost) diffHost.hidden = true;
      if (empty) empty.hidden = true;
      if (shell) shell.hidden = true;
      if (scopeWb) scopeWb.hidden = false;
      const bcIcon2 = $("breadcrumbIcon");
      if (bcIcon2) bcIcon2.hidden = true;
      $("breadcrumbPath").textContent = "\u539F\u751F\u793A\u6CE2\u5668 \xB7 \u5FEB\u6377\u952E: / \u641C\u7D22 | Space \u51BB\u7ED3 | R \u590D\u4F4D | A AutoY | D \u52A8\u6001Y | C \u6E05\u7A7A | T \u89E6\u53D1\u5F85\u673A";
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
      if (monacoEditor2) monacoEditor2.setModel(null);
      const bcIcon2 = $("breadcrumbIcon");
      if (bcIcon2) bcIcon2.hidden = true;
      $("breadcrumbPath").textContent = "\u6253\u5F00\u5DE6\u4FA7\u5DE5\u7A0B\u6587\u4EF6\u5F00\u59CB\u7F16\u8F91\u4E0E\u6D4F\u89C8";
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
      if (monacoEditor2 && tab.model) {
        if (monacoEditor2.getModel() !== tab.model) {
          monacoEditor2.setModel(tab.model);
        }
        if (jumpLine && jumpLine > 0) jumpToLine(jumpLine);
        else if (tab.viewState) monacoEditor2.restoreViewState(tab.viewState);
        syncEditorDecorations();
        monacoEditor2.layout();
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
    $("editorDirtyHint").textContent = tab.externalConflict ? "\u5916\u90E8\u4FEE\u6539\u51B2\u7A81" : tab.externalDeleted ? "\u78C1\u76D8\u6587\u4EF6\u5DF2\u5220\u9664" : tab.dirty ? "\u672A\u4FDD\u5B58 (Ctrl+S)" : "";
    syncConflictBannerForActiveTab();
  }
  function renderEditorTabs() {
    const bar = $("editorTabs");
    const monacoEditor2 = getMonacoEditor();
    bar.replaceChildren();
    for (const t2 of state.openTabs) {
      const active = t2.path === state.activeTabPath;
      const ext = t2.name.split(".").pop()?.toLowerCase();
      const duplicate = state.openTabs.some((other) => other !== t2 && other.name === t2.name);
      const tabClasses = [
        "editor-tab",
        t2.externalConflict ? "tab-conflict" : "",
        t2.externalDeleted ? "tab-deleted" : ""
      ].filter(Boolean).join(" ");
      const tabLabel = t2.externalConflict ? `\u26A0 ${t2.name}` : t2.externalDeleted ? `${t2.name} (\u5DF2\u5220\u9664)` : t2.dirty ? `\u25CF ${t2.name}` : t2.name;
      const item = el("div", {
        class: tabClasses,
        title: t2.kind === "scope" ? "\u539F\u751F\u793A\u6CE2\u5668\uFF08\u5173\u95ED\u6807\u7B7E\u4E0D\u4F1A\u4E2D\u65AD\u540E\u53F0\u5F55\u5236\uFF09" : displayPath(t2.path),
        role: "tab",
        "aria-selected": active ? "true" : "false",
        onclick: () => {
          if (state.activeTabPath !== t2.path) {
            const cur = state.openTabs.find((x) => x.path === state.activeTabPath);
            if (cur && cur.kind !== "scope") {
              if (monacoEditor2 && !cur.diffMode && monacoEditor2.getModel() === cur.model) {
                cur.viewState = monacoEditor2.saveViewState();
              }
              pushNavHistory(cur.path, getCaretContext().lineNum);
            }
            state.activeTabPath = t2.path;
            renderEditorTabs();
            syncEditorView(null);
            scheduleSaveWorkspaceMemory();
          }
        }
      }, [
        t2.kind === "scope" ? el("span", { text: "\u{1F4C8}", "aria-hidden": "true" }) : createFileIcon(t2.name),
        el("span", { text: tabLabel }),
        duplicate && t2.kind !== "scope" ? el("small", { text: displayPath(t2.path).split(/[\\/]/).slice(-3, -1).join("/") }) : null,
        el("button", {
          type: "button",
          class: "tab-close",
          text: "\xD7",
          "aria-label": `\u5173\u95ED ${t2.name}`,
          onclick: (e) => {
            e.stopPropagation();
            if (t2.kind !== "scope" && t2.dirty && !window.confirm(`"${t2.name}" \u6709\u672A\u4FDD\u5B58\u4FEE\u6539\uFF0C\u786E\u5B9A\u5173\u95ED\uFF1F`)) return;
            if (t2.kind === "scope") window.__mcuOnScopeTabClosed?.();
            else disposeTabModel(t2);
            state.openTabs = state.openTabs.filter((x) => x.path !== t2.path);
            if (state.activeTabPath === t2.path) {
              state.activeTabPath = state.openTabs.at(-1)?.path || null;
            }
            renderEditorTabs();
            syncEditorView(null);
            scheduleSaveWorkspaceMemory();
          }
        })
      ]);
      bar.appendChild(item);
      if (active) item.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }
  async function openEditorFile(filePath, jumpLine, diagInfo, recordHistory = true) {
    const reqKey = normalizePathKey(filePath);
    const monacoEditor2 = getMonacoEditor();
    const curTab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    const curLine = curTab ? getCaretContext().lineNum : 1;
    let tab = state.openTabs.find((t2) => normalizePathKey(t2.path) === reqKey);
    if (!tab) {
      const { status, json } = await api(`/api/project/file?path=${encodeURIComponent(filePath)}`);
      if (!json.ok) {
        const msg = json.error?.message || "denied";
        logEvent(`Cannot open file: ${msg}`, "error");
        if (status === 404 && json.error?.path) {
          const missingPath = json.error.path;
          showDiagBanner(`\u7F3A\u5931\u6587\u4EF6: ${displayPath(missingPath)}`, true, "\u521B\u5EFA\u8BE5\u6587\u4EF6", async () => {
            const { json: cJson } = await api("/api/project/file/create", {
              method: "POST",
              body: JSON.stringify({ path: missingPath })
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
          showDiagBanner(`\u65E0\u6CD5\u6253\u5F00\u6587\u4EF6: ${msg}`, false, null, null);
        }
        return;
      }
      const cleanPath = displayPath(json.data.path);
      if (json.data.lossy_utf8) {
        logEvent(`\u6587\u4EF6\u542B\u975E UTF-8 \u5B57\u7B26\uFF0C\u5DF2\u6309\u517C\u5BB9\u6A21\u5F0F\u53EA\u8BFB\u89E3\u7801\u663E\u793A: ${cleanPath}`, "info");
      }
      const canonKey = normalizePathKey(cleanPath);
      tab = state.openTabs.find((t2) => normalizePathKey(t2.path) === canonKey);
      if (!tab) {
        const name = cleanPath.split(/[\\/]/).pop() || cleanPath;
        const raw = json.data.content || "";
        const eol = raw.includes("\r\n") ? "\r\n" : "\n";
        const normalized = raw.replace(/\r\n/g, "\n");
        let model = null;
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
          changeDisposable: null
        };
        if (model) {
          const capturedTab = tab;
          tab.changeDisposable = model.onDidChangeContent(() => {
            if (isSyncingModelNow()) return;
            capturedTab.content = model.getValue();
            capturedTab.dirty = capturedTab.content !== capturedTab.originalContent;
            renderEditorTabs();
            $("editorDirtyHint").textContent = capturedTab.dirty ? "\u672A\u4FDD\u5B58 (Ctrl+S)" : "";
            lspClient.didChange(capturedTab);
          });
          applyDiagnosticsToTab(tab);
          lspClient.didOpen(tab);
        }
        state.openTabs.push(tab);
      }
    }
    if (curTab && monacoEditor2 && monacoEditor2.getModel() === curTab.model) {
      curTab.viewState = monacoEditor2.saveViewState();
    }
    if (recordHistory && curTab) {
      const targetKey = normalizePathKey(tab.path);
      const curKey = normalizePathKey(curTab.path);
      if (targetKey !== curKey || jumpLine && jumpLine !== curLine) {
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
        null
      );
    } else {
      $("editorDiagBanner").hidden = true;
    }
  }
  async function triggerGotoDefinition(overrideCtx) {
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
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
        target: state.activeTarget?.name || void 0,
        file: tab.path,
        line: lineNum,
        symbol: symbol || void 0,
        line_text: lineText
      })
    });
    if (!json.ok || !json.data?.matches?.length) {
      $("editorDirtyHint").textContent = symbol ? `\u672A\u627E\u5230\u5B9A\u4E49: ${symbol}` : "\u672A\u627E\u5230\u5934\u6587\u4EF6";
      logEvent(`Go-to-definition: no match for '${symbol || (lineText || "").trim()}'`);
      return;
    }
    const target = json.data.matches[0];
    await openEditorFile(target.file, target.line || 1, null, true);
    if (json.data.matches.length > 1) {
      $("editorDirtyHint").textContent = `\u5DF2\u8DF3\u8F6C (${json.data.matches.length} \u5904\u5339\u914D)`;
    }
  }
  async function navHistory(dir) {
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    const curLine = tab ? getCaretContext().lineNum : 1;
    if (dir < 0 && state.navBack.length) {
      const dest = state.navBack.pop();
      if (tab) state.navForward.push({ path: tab.path, line: curLine });
      updateNavButtons();
      await openEditorFile(dest.path, dest.line, null, false);
    } else if (dir > 0 && state.navForward.length) {
      const dest = state.navForward.pop();
      if (tab) state.navBack.push({ path: tab.path, line: curLine });
      updateNavButtons();
      await openEditorFile(dest.path, dest.line, null, false);
    }
  }
  async function saveTab(tab, force = false) {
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
          expected_mtime_ms: tab.mtimeMs ?? void 0,
          force
        })
      });
      if (status === 404 && tab.externalDeleted) {
        const recreated = await api("/api/project/file/create", {
          method: "POST",
          body: JSON.stringify({
            path: tab.path,
            content: diskContent
          })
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
  async function saveAllDirtyTabs(filter) {
    const dirtyTabs = state.openTabs.filter((t2) => t2.dirty && (!filter || filter(t2)));
    const savedNames = [];
    const failedNames = [];
    let firstConflictTab = null;
    for (const t2 of dirtyTabs) {
      if (await saveTab(t2)) {
        savedNames.push(t2.name);
      } else {
        failedNames.push(t2.name);
        if (!firstConflictTab && (t2.externalConflict || t2.externalDeleted)) {
          firstConflictTab = t2;
        }
      }
    }
    if (firstConflictTab) {
      const active = state.openTabs.find((t2) => t2.path === state.activeTabPath);
      if (!active?.externalConflict && !active?.externalDeleted) {
        state.activeTabPath = firstConflictTab.path;
      }
      renderEditorTabs();
      syncEditorView(null);
    } else if (dirtyTabs.length) {
      renderEditorTabs();
      if (state.activeTabPath) {
        const cur = state.openTabs.find((t2) => t2.path === state.activeTabPath);
        $("editorDirtyHint").textContent = cur?.dirty ? "\u672A\u4FDD\u5B58 (Ctrl+S)" : "\u5DF2\u4FDD\u5B58";
      }
    }
    return { savedNames, failedNames };
  }
  async function saveAllDirtyFilesCommand() {
    const dirty = state.openTabs.filter((t2) => t2.kind !== "scope" && t2.dirty);
    if (dirty.length === 0) {
      $("editorDirtyHint").textContent = "\u65E0\u672A\u4FDD\u5B58\u66F4\u6539";
      return;
    }
    const { savedNames, failedNames } = await saveAllDirtyTabs((t2) => t2.kind !== "scope");
    if (failedNames.length > 0) {
      $("editorDirtyHint").textContent = "\u5B58\u5728\u5916\u90E8\u4FEE\u6539\u51B2\u7A81\u6216\u4FDD\u5B58\u5931\u8D25";
      logEvent(`\u90E8\u5206\u6587\u4EF6\u672A\u4FDD\u5B58\u6216\u5B58\u5728\u5916\u90E8\u4FEE\u6539\u51B2\u7A81: ${failedNames.join(", ")}`, "error");
    } else {
      $("editorDirtyHint").textContent = savedNames.length > 1 ? `\u5DF2\u4FDD\u5B58 ${savedNames.length} \u4E2A\u6587\u4EF6` : "\u5DF2\u4FDD\u5B58";
    }
  }
  function promptGoToLine() {
    if (!state.activeTabPath) return;
    const raw = window.prompt("\u8DF3\u8F6C\u5230\u884C\u53F7 (1..N):", "1");
    if (!raw) return;
    const n = Number(raw);
    if (Number.isInteger(n) && n > 0) jumpToLine(n);
  }
  function closeActiveTab() {
    const cur = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    if (!cur) return;
    if (cur.kind !== "scope" && cur.dirty && !window.confirm(`"${cur.name}" \u6709\u672A\u4FDD\u5B58\u4FEE\u6539\uFF0C\u786E\u5B9A\u5173\u95ED\uFF1F`)) return;
    if (cur.kind === "scope") window.__mcuOnScopeTabClosed?.();
    else disposeTabModel(cur);
    state.openTabs = state.openTabs.filter((x) => x.path !== cur.path);
    state.activeTabPath = state.openTabs.at(-1)?.path || null;
    renderEditorTabs();
    syncEditorView(null);
    scheduleSaveWorkspaceMemory();
  }
  function closeAllTabs() {
    if (state.openTabs.some((t2) => t2.kind !== "scope" && t2.dirty) && !window.confirm("\u6709\u672A\u4FDD\u5B58\u6587\u4EF6\uFF0C\u786E\u5B9A\u5168\u90E8\u5173\u95ED\uFF1F")) return;
    state.openTabs.forEach((t2) => {
      if (t2.kind === "scope") window.__mcuOnScopeTabClosed?.();
      else disposeTabModel(t2);
    });
    state.openTabs = [];
    state.activeTabPath = null;
    renderEditorTabs();
    syncEditorView(null);
    scheduleSaveWorkspaceMemory();
  }

  // src/editor/monaco.ts
  var monacoEditor = null;
  var monacoDecorations = null;
  var monacoDiffEditor = null;
  var diffOriginalModel = null;
  var diffActiveTabPath = null;
  var isSyncingModel = false;
  var lastHwBreakpoints = [];
  var debugContextKey = null;
  var debugModeActive = false;
  function setMonacoDebugContext(active) {
    debugModeActive = Boolean(active);
    debugContextKey?.set(debugModeActive);
  }
  function getSelectedVariableExpression() {
    if (!monacoEditor) return null;
    const model = monacoEditor.getModel();
    const sel = monacoEditor.getSelection();
    if (!model || !sel || sel.isEmpty()) return null;
    const raw = (model.getValueInRange(sel) || "").trim();
    if (!raw || /[\r\n]/.test(raw)) return null;
    return raw;
  }
  function getSelectedExpressionForScope() {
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
    const isIdentChar = (c) => /[A-Za-z0-9_.\[\]]/.test(c);
    let l = col;
    let r = col;
    while (l > 0 && isIdentChar(line[l - 1])) l--;
    while (r < line.length && isIdentChar(line[r])) r++;
    const expr = line.slice(l, r).replace(/^\.+|\.+$/g, "").trim();
    return expr || null;
  }
  var MAX_PREVIEW_MODELS = 24;
  var previewModelQueue = [];
  function unmarkPreviewModel(uriStr) {
    const idx = previewModelQueue.indexOf(uriStr);
    if (idx !== -1) previewModelQueue.splice(idx, 1);
  }
  async function ensurePreviewModel(filePath, uri) {
    if (!window.monaco?.editor || !uri) return null;
    const existing = window.monaco.editor.getModel(uri);
    if (existing) return existing;
    try {
      const { json } = await api(`/api/project/file?path=${encodeURIComponent(filePath)}`);
      if (!json.ok) return null;
      const raced = window.monaco.editor.getModel(uri);
      if (raced) return raced;
      const cleanPath = displayPath(json.data?.path || filePath);
      const name = cleanPath.split(/[\\/]/).pop() || cleanPath;
      const normalized = (json.data?.content || "").replace(/\r\n/g, "\n");
      const model = window.monaco.editor.createModel(normalized, detectMonacoLanguage(name), uri);
      const uriStr = uri.toString();
      previewModelQueue.push(uriStr);
      while (previewModelQueue.length > MAX_PREVIEW_MODELS) {
        const oldestStr = previewModelQueue.shift();
        const oldUri = window.monaco.Uri.parse(oldestStr);
        const isOpenTab = state.openTabs.some(
          (t2) => t2.model && t2.model.uri.toString() === oldestStr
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
  function getMonacoEditor() {
    return monacoEditor;
  }
  function setSyncingModel(v) {
    isSyncingModel = v;
  }
  function isSyncingModelNow() {
    return isSyncingModel;
  }
  function getMonacoTheme() {
    const explicit = document.documentElement.getAttribute("data-theme");
    if (explicit === "light") return "vs";
    if (explicit === "dark") return "vs-dark";
    return window.matchMedia?.("(prefers-color-scheme: light)").matches ? "vs" : "vs-dark";
  }
  function syncMonacoTheme() {
    if (window.monaco?.editor) {
      window.monaco.editor.setTheme(getMonacoTheme());
    }
  }
  function detectMonacoLanguage(name) {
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
  function pathToMonacoUri(cleanPath) {
    return window.monaco.Uri.file(displayPath(cleanPath).replace(/\\/g, "/"));
  }
  function monacoUriToPath(uri) {
    if (!uri) return "";
    const p = uri.path || "";
    return p.replace(/^\/([a-zA-Z]:)/, "$1").replace(/\//g, "\\");
  }
  function resolveDiagFileKey(diagFile) {
    if (!diagFile) return "";
    const isAbs = /^[a-zA-Z]:[\\/]/.test(diagFile) || diagFile.startsWith("\\\\");
    const full = !isAbs && state.project?.base_dir ? `${state.project.base_dir}\\${diagFile}` : diagFile;
    return normalizePathKey(full);
  }
  function applyDiagnosticsToTab(tab) {
    if (!tab?.model || !window.monaco?.editor) return;
    const tabKey = normalizePathKey(tab.path);
    const maxLine = tab.model.getLineCount();
    const markers = [];
    for (const d of state.lastDiagnostics || []) {
      if (!d?.file) continue;
      if (resolveDiagFileKey(d.file) !== tabKey) continue;
      const line = Math.max(1, Math.min(d.line || 1, maxLine));
      const lineText = tab.model.getLineContent(line) || "";
      const startCol = Math.max(1, Math.min(d.column || 1, Math.max(1, lineText.length + 1)));
      const endCol = Math.max(startCol + 1, lineText.length + 1);
      const severity = d.severity === "error" ? window.monaco.MarkerSeverity.Error : d.severity === "warning" ? window.monaco.MarkerSeverity.Warning : window.monaco.MarkerSeverity.Info;
      markers.push({
        severity,
        message: d.message || "",
        startLineNumber: line,
        startColumn: startCol,
        endLineNumber: line,
        endColumn: endCol,
        source: "mcu-build"
      });
    }
    window.monaco.editor.setModelMarkers(tab.model, "mcu-build", markers);
  }
  function applyDiagnosticsToAllModels() {
    for (const tab of state.openTabs) applyDiagnosticsToTab(tab);
  }
  function syncEditorDecorations() {
    if (!monacoEditor || !monacoDecorations || !window.monaco) return;
    const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
    if (!tab?.model) {
      monacoDecorations.set([]);
      return;
    }
    const maxLine = tab.model.getLineCount();
    const key = normalizePathKey(tab.path);
    const bpSet = state.sourceBreakpoints.get(key);
    const decs = [];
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
        const failed = Boolean(bound && (bound.last_error || bound.enabled === false && !savedCfg?.enabled));
        const disabled = bound ? bound.enabled === false && !failed : savedCfg ? !savedCfg.enabled : false;
        const cond = bound?.condition || savedCfg?.condition || null;
        const cnt = bound?.hit_count_target ?? savedCfg?.hit_count_target ?? 1;
        const cmd = bound?.command || savedCfg?.command || null;
        const isCond = Boolean(cond || cnt > 1 || cmd);
        const extraParts = [];
        if (cond) extraParts.push(`if: ${cond}`);
        if (cnt > 1) extraParts.push(`Count: ${bound?.hit_count || 0}/${cnt}`);
        if (cmd) extraParts.push(`Log: ${cmd}`);
        if (bound?.total_hits) extraParts.push(`Hits: ${bound.total_hits}`);
        const extra = extraParts.length ? `
${extraParts.join(" \xB7 ")}` : "";
        const hover = failed ? `\u65AD\u70B9\u9519\u8BEF (Line ${ln}) @ 0x${bound.address.toString(16).padStart(8, "0")} \u2014 ${bound.last_error || "\u6062\u590D\u5931\u8D25"}${extra}` : disabled ? `\u5DF2\u7981\u7528\u65AD\u70B9 (Line ${ln})${extra}` : bound ? `${isCond ? "\u6761\u4EF6\u65AD\u70B9" : "\u6E90\u7801\u65AD\u70B9"} (Line ${ln}) @ 0x${bound.address.toString(16).padStart(8, "0")}${extra}` : `${isCond ? "\u6761\u4EF6\u65AD\u70B9" : "\u65AD\u70B9"} (Line ${ln})${extra}`;
        const glyphClass = failed ? "monaco-bp-glyph monaco-bp-glyph-failed" : disabled ? "monaco-bp-glyph monaco-bp-glyph-disabled" : isCond ? "monaco-bp-glyph monaco-bp-glyph-cond" : "monaco-bp-glyph";
        decs.push({
          range: new window.monaco.Range(ln, 1, ln, 1),
          options: {
            isWholeLine: true,
            glyphMarginClassName: glyphClass,
            className: "monaco-bp-line",
            glyphMarginHoverMessage: { value: hover }
          }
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
          glyphMarginHoverMessage: { value: `\u5F53\u524D\u505C\u6838 PC (Line ${pcLine})` }
        }
      });
    }
    monacoDecorations.set(decs);
  }
  function toggleSourceBreakpoint(filePath, lineNum) {
    if (!filePath || !lineNum || lineNum < 1) return;
    const key = normalizePathKey(filePath);
    let set = state.sourceBreakpoints.get(key);
    if (!set) {
      set = /* @__PURE__ */ new Set();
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
    if (state.activeSession) {
      api("/api/debug/breakpoint", {
        method: "POST",
        body: JSON.stringify({
          session_id: state.activeSession?.session_id,
          action: adding ? "set" : "clear",
          file: filePath,
          line: lineNum
        })
      }).then(({ json }) => {
        if (!json.ok) {
          logEvent(`Source BP ${adding ? "set" : "clear"} failed (${lineNum}): ${json.error?.message || "no line mapping"}`, "error");
          return;
        }
        const details = json.data?.breakpoint_details || [];
        state.boundBreakpoints = details;
        if (adding) {
          const base = (filePath.split(/[\\/]/).pop() || "").toLowerCase();
          const snapped = details.find((b) => {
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
            logEvent(`BP snapped from line ${lineNum} \u2192 ${snapped.line} (0x${snapped.address.toString(16).padStart(8, "0")})`, "info");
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
  function renderBreakpointsList(hwBreakpoints, details) {
    if (Array.isArray(hwBreakpoints)) lastHwBreakpoints = hwBreakpoints;
    if (Array.isArray(details)) state.boundBreakpoints = details;
    const bpList = $("bpList");
    if (!bpList) return;
    bpList.replaceChildren();
    const bpBadge = $("bpCountBadge");
    if (bpBadge) {
      let sourceCount = 0;
      for (const s of state.sourceBreakpoints.values()) sourceCount += s.size;
      const wpCount = (state.boundBreakpoints || []).filter((b) => b.kind === "watchpoint").length || (state.breakpointConfigs || []).filter((c) => c.kind === "watchpoint").length;
      bpBadge.textContent = String(Math.max(lastHwBreakpoints.length + wpCount, sourceCount + wpCount));
    }
    const shownAddrs = /* @__PURE__ */ new Set();
    for (const [key, set] of state.sourceBreakpoints.entries()) {
      const openTab = state.openTabs.find((t2) => normalizePathKey(t2.path) === key);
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
        const suffix = `${cond ? ` [if ${cond}]` : ""}${cnt > 1 ? ` [\xD7${cnt}]` : ""}`;
        const label = failed ? `\u26A0 ${baseName}:${ln}${suffix} (${bound.last_error})` : bound ? `${enabled ? "\u25CF" : "\u25CB"} ${baseName}:${ln} @ 0x${bound.address.toString(16).padStart(8, "0")}${suffix}` : `\u25CB ${baseName}:${ln}${suffix} (\u5F85\u540C\u6B65)`;
        bpList.appendChild(el("div", { class: "section-row" }, [
          el("button", {
            type: "button",
            class: `btn btn-xs mono ${failed ? "bp-badge-failed" : bound ? "bp-badge-bound" : "bp-badge-pending"}`,
            style: "border:none;background:transparent;padding:0;text-align:left;cursor:pointer;overflow:hidden;text-overflow:ellipsis;white-space:nowrap",
            text: label,
            onclick: () => openEditorFile(fullPath, ln, null, true)
          }),
          el("span", { style: "display:flex;gap:2px;flex-shrink:0" }, [
            el("button", {
              type: "button",
              class: "btn btn-xs",
              title: "\u7F16\u8F91\u6761\u4EF6\u65AD\u70B9",
              text: "\u270E",
              onclick: () => openBreakpointsDialog({
                expression: `${fullPath}:${ln}`,
                condition: cond || "",
                count: cnt,
                command: bound?.command || savedCfg?.command || "",
                editId: bound?.id
              })
            }),
            el("button", {
              type: "button",
              class: "btn btn-xs",
              text: "\xD7",
              onclick: () => toggleSourceBreakpoint(fullPath, ln)
            })
          ])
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
          text: `${bp.enabled === false ? "\u25CB" : "\u25C6"} ${bp.expression || `0x${bp.address.toString(16)}`} [${acc} ${bp.size || 4}B${bp.watchpoint_mode === "hw_value" || bp.hw_match_value != null ? " \xB7 HW" : bp.watchpoint_mode === "sw_poll" ? " \xB7 SW-Poll" : bp.condition ? " \xB7 SW" : ""}]${condSuffix}`,
          title: bp.watchpoint_mode === "hw_value" || bp.hw_match_value != null ? "DWT \u786C\u4EF6\u6570\u636E\u503C\u5339\u914D\u5DF2\u542F\u7528\uFF08\u96F6\u505C\u6838\u5168\u901F\u8FD0\u884C\uFF09" : bp.watchpoint_mode === "sw_poll" ? "\u68C0\u6D4B\u5230\u9AD8\u9891\u5199\u5165\uFF0C\u5DF2\u81EA\u52A8\u5207\u6362\u4E3A\u96F6\u505C\u6838\u9AD8\u901F\u76D1\u6D4B\uFF08\u63A5\u8FD1\u76EE\u6807\u503C\u65F6\u81EA\u52A8\u91CD\u88C5 DWT \u7CBE\u786E\u6355\u83B7\uFF09" : bp.condition ? "\u5F53\u524D\u82AF\u7247\u4E0D\u652F\u6301 DWT DATAVMATCH \u6216\u6761\u4EF6\u975E\u7B80\u5355\u76F8\u7B49\uFF0C\u5DF2\u542F\u7528\u8F6F\u4EF6\u6761\u4EF6\u8BC4\u4F30" : void 0
        }),
        el("span", { style: "display:flex;gap:2px;flex-shrink:0" }, [
          el("button", {
            type: "button",
            class: "btn btn-xs",
            title: "\u7F16\u8F91\u6570\u636E\u65AD\u70B9",
            text: "\u270E",
            onclick: () => openBreakpointsDialog({
              expression: bp.expression || `0x${bp.address.toString(16).padStart(8, "0")}`,
              condition: bp.condition || "",
              count: bp.hit_count_target || 1,
              command: bp.command || "",
              access: bp.access || "write",
              size: bp.size || 4,
              editId: bp.id
            })
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs",
            text: "\xD7",
            onclick: async () => {
              const { json } = await api("/api/debug/breakpoint", {
                method: "POST",
                body: JSON.stringify({
                  session_id: state.activeSession?.session_id,
                  action: "clear",
                  id: bp.id
                })
              });
              if (json.ok) renderBreakpointsList(json.data?.breakpoints || [], json.data?.breakpoint_details || []);
            }
          })
        ])
      ]));
    }
    for (const bp of lastHwBreakpoints) {
      if (shownAddrs.has(bp)) continue;
      const detail = (state.boundBreakpoints || []).find((b) => b.address === bp);
      const failed = Boolean(detail && detail.enabled === false);
      const loc = detail?.file && detail?.line ? ` (${detail.file.split(/[\\/]/).pop()}:${detail.line})` : detail?.symbol ? ` (${detail.symbol})` : "";
      bpList.appendChild(el("div", { class: "section-row" }, [
        el("span", {
          class: failed ? "bp-badge-failed" : "bp-badge-bound",
          text: failed ? `\u26A0 0x${bp.toString(16).padStart(8, "0")}${loc} (\u6062\u590D\u5931\u8D25)` : `\u25CF 0x${bp.toString(16).padStart(8, "0")}${loc}`
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "\xD7",
          onclick: async () => {
            const { json } = await api("/api/debug/breakpoint", {
              method: "POST",
              body: JSON.stringify({
                session_id: state.activeSession?.session_id,
                action: "clear",
                address: bp
              })
            });
            if (json.ok) renderBreakpointsList(json.data?.breakpoints || [], json.data?.breakpoint_details || []);
          }
        })
      ]));
    }
  }
  function closeConflictDiffEditor() {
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
  function openConflictDiffEditor(tab) {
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
        scrollBeyondLastLine: false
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
      detectMonacoLanguage(tab.name)
    );
    monacoDiffEditor.setModel({
      original: diffOriginalModel,
      modified: tab.model
    });
    diffActiveTabPath = tab.path;
    host.hidden = false;
    monacoDiffEditor.layout();
  }
  function disposeTabModel(tab) {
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
  function initMonacoEditor() {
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
      wordWrap: "off"
    });
    monacoDecorations = monacoEditor.createDecorationsCollection([]);
    debugContextKey = monacoEditor.createContextKey("mcuDebugActive", debugModeActive);
    monacoEditor.onDidChangeCursorPosition((e) => {
      $("cursorStatus").textContent = `Ln ${e.position.lineNumber}, Col ${e.position.column}`;
    });
    monacoEditor.onMouseDown((e) => {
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
              editId: bound?.id
            });
          }
          return;
        }
        toggleSourceBreakpoint(state.activeTabPath, e.target.position.lineNumber);
      }
    });
    M.languages.registerDefinitionProvider(["c", "cpp"], {
      provideDefinition: async (model, position) => {
        const lineText = model.getLineContent(position.lineNumber) || "";
        const word = model.getWordAtPosition(position);
        let originRange = word ? new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn) : void 0;
        const incM = /^\s*#\s*include\s*([<"])([^>"]+)([>"])/.exec(lineText);
        if (incM) {
          const specStart = lineText.indexOf(incM[2], incM.index) + 1;
          const specEnd = specStart + incM[2].length;
          if (position.column >= specStart - 1 && position.column <= specEnd + 1) {
            originRange = new M.Range(position.lineNumber, specStart, position.lineNumber, specEnd);
          }
        }
        const enrichLocations = async (locs2) => {
          if (!locs2.length) return null;
          const first = locs2[0];
          const firstPath = monacoUriToPath(first.uri);
          const targetModel = firstPath ? await ensurePreviewModel(firstPath, first.uri) : null;
          return locs2.map((loc, idx) => {
            let range = loc.range;
            if (idx === 0 && targetModel) {
              const line = Math.max(1, Math.min(range.startLineNumber || 1, targetModel.getLineCount()));
              const endLine = Math.max(line, Math.min(range.endLineNumber || line, targetModel.getLineCount()));
              const endCol = range.startLineNumber === range.endLineNumber && range.startColumn === range.endColumn ? targetModel.getLineMaxColumn(line) : range.endColumn;
              range = new M.Range(line, Math.max(1, range.startColumn || 1), endLine, Math.max(2, endCol));
            }
            return {
              uri: loc.uri,
              range,
              originSelectionRange: originRange,
              targetSelectionRange: range
            };
          });
        };
        if (lspClient.ready) {
          try {
            const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
            const res = await lspClient.request("textDocument/definition", {
              textDocument: { uri },
              position: { line: position.lineNumber - 1, character: position.column - 1 }
            });
            const locs2 = lspLocationsToMonaco(M, res);
            if (locs2.length) return enrichLocations(locs2);
          } catch {
          }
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
            target: state.activeTarget?.name || void 0,
            file: filePath,
            line: position.lineNumber,
            symbol: symbol || void 0,
            line_text: lineText
          })
        });
        if (!json.ok || !json.data?.matches?.length) return null;
        const locs = json.data.matches.map((m) => {
          const line = Math.max(1, m.line || 1);
          return {
            uri: pathToMonacoUri(m.file),
            range: new M.Range(line, 1, line, 1)
          };
        });
        return enrichLocations(locs);
      }
    });
    M.languages.registerCompletionItemProvider(["c", "cpp"], {
      triggerCharacters: [".", ">", ":", "#"],
      provideCompletionItems: async (model, position) => {
        const word = model.getWordUntilPosition(position);
        const defaultRange = new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn);
        if (lspClient.ready) {
          try {
            const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
            const res = await lspClient.request("textDocument/completion", {
              textDocument: { uri },
              position: { line: position.lineNumber - 1, character: position.column - 1 }
            });
            const items2 = Array.isArray(res) ? res : res?.items || [];
            return {
              suggestions: items2.map((it) => ({
                label: it.label,
                kind: mapLspCompletionKind(M, it.kind),
                detail: it.detail || void 0,
                documentation: typeof it.documentation === "string" ? it.documentation : it.documentation?.value,
                insertText: it.textEdit?.newText || it.insertText || it.label,
                range: it.textEdit?.range ? lspRangeToMonaco(M, it.textEdit.range) : defaultRange,
                sortText: it.sortText || void 0
              }))
            };
          } catch {
          }
        }
        const suggestions = [];
        for (const kw of FALLBACK_CPP_KEYWORDS) {
          suggestions.push({
            label: kw,
            kind: M.languages.CompletionItemKind.Keyword,
            insertText: kw,
            range: defaultRange
          });
        }
        for (const sym of state.symbolsCache || []) {
          if (!sym?.name) continue;
          const addr = sym.address !== null && sym.address !== void 0 ? ` @ 0x${sym.address.toString(16)}` : "";
          suggestions.push({
            label: sym.name,
            kind: M.languages.CompletionItemKind.Variable,
            detail: `${sym.scalar_type || "symbol"}${addr}`,
            insertText: sym.name,
            range: defaultRange
          });
        }
        return { suggestions };
      }
    });
    M.languages.registerHoverProvider(["c", "cpp"], {
      provideHover: async (model, position) => {
        if (lspClient.ready) {
          try {
            const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
            const res = await lspClient.request("textDocument/hover", {
              textDocument: { uri },
              position: { line: position.lineNumber - 1, character: position.column - 1 }
            });
            if (res?.contents) {
              const raw = Array.isArray(res.contents) ? res.contents : [res.contents];
              const contents = raw.map((c) => {
                if (typeof c === "string") return { value: c };
                if (c.language) return { value: `\`\`\`${c.language}
${c.value}
\`\`\`` };
                return { value: c.value || "" };
              }).filter((c) => c.value);
              if (contents.length) {
                return {
                  contents,
                  range: res.range ? lspRangeToMonaco(M, res.range) : void 0
                };
              }
            }
          } catch {
          }
        }
        const word = model.getWordAtPosition(position);
        if (!word?.word) return null;
        const sym = (state.symbolsCache || []).find((s) => s.name === word.word || s.qualified_name === word.word);
        if (!sym) return null;
        const addr = sym.address !== null && sym.address !== void 0 ? `0x${sym.address.toString(16).padStart(8, "0")}` : "N/A";
        return {
          range: new M.Range(position.lineNumber, word.startColumn, position.lineNumber, word.endColumn),
          contents: [{
            value: `**${sym.name}** \u2014 \`${sym.scalar_type || "?"}\` @ \`${addr}\` (${sym.region_kind || "unknown"}, ${sym.writability || "ro"})`
          }]
        };
      }
    });
    M.languages.registerReferenceProvider(["c", "cpp"], {
      provideReferences: async (model, position, context) => {
        if (!lspClient.ready) return [];
        try {
          const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
          const res = await lspClient.request("textDocument/references", {
            textDocument: { uri },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
            context: { includeDeclaration: context?.includeDeclaration !== false }
          });
          return lspLocationsToMonaco(M, res);
        } catch {
          return [];
        }
      }
    });
    M.languages.registerRenameProvider(["c", "cpp"], {
      provideRenameEdits: async (model, position, newName) => {
        if (!lspClient.ready) return null;
        try {
          const uri = lspClient.uriForPath(monacoUriToPath(model.uri));
          const res = await lspClient.request("textDocument/rename", {
            textDocument: { uri },
            position: { line: position.lineNumber - 1, character: position.column - 1 },
            newName
          });
          if (!res) return null;
          const edits = [];
          const pushChanges = (uriStr, textEdits) => {
            const p = lspClient.pathFromUri(uriStr);
            if (!p) return;
            const resource = pathToMonacoUri(p);
            for (const te of textEdits || []) {
              edits.push({
                resource,
                textEdit: { range: lspRangeToMonaco(M, te.range), text: te.newText }
              });
            }
          };
          if (res.changes) {
            for (const [u, tes] of Object.entries(res.changes)) pushChanges(u, tes);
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
      }
    });
    M.editor.registerEditorOpener({
      openCodeEditor: (_source, resource, selectionOrPosition) => {
        const targetPath = monacoUriToPath(resource);
        if (!targetPath) return false;
        const targetLine = selectionOrPosition?.startLineNumber || selectionOrPosition?.lineNumber || 1;
        openEditorFile(targetPath, targetLine, null, true);
        return true;
      }
    });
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
      label: "\u7F16\u8F91\u6761\u4EF6\u65AD\u70B9 (Edit Conditional Breakpoint)\u2026",
      contextMenuGroupId: "navigation",
      contextMenuOrder: 20,
      run: (ed) => {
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
          editId: bound?.id
        });
      }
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

  // src/debug/trace.ts
  var traceActive = false;
  var traceTimer = null;
  var traceNextSeq = 0;
  function readTraceConfig() {
    const coreMhz = Number.parseFloat($("traceCoreClk")?.value || "480");
    const swoKhz = Number.parseFloat($("traceSwoBaud")?.value || "2000");
    const mode = $("traceMode")?.value || "uart";
    const dsTrace = state.targetOptions?.debug?.driver_setup?.trace;
    return {
      core_clock_hz: Math.round((Number.isFinite(coreMhz) && coreMhz > 0 ? coreMhz : 480) * 1e6),
      swo_baud_hz: Math.round((Number.isFinite(swoKhz) && swoKhz > 0 ? swoKhz : 2e3) * 1e3),
      mode,
      itm_enable_mask: dsTrace?.itm_enable_mask ?? 4294967295,
      itm_privilege_mask: dsTrace?.itm_privilege_mask ?? 0,
      timestamps_enable: Boolean(dsTrace?.timestamps_enable),
      pc_sampling_enable: Boolean(dsTrace?.pc_sampling_enable),
      trace_events_mask: dsTrace?.trace_events_mask ?? 0
    };
  }
  function stopTracePolling() {
    if (traceTimer !== null) {
      window.clearInterval(traceTimer);
      traceTimer = null;
    }
    traceActive = false;
    const btn = $("traceToggleBtn");
    if (btn) btn.textContent = "\u25B6 \u542F\u52A8 Trace";
  }
  async function pollTraceOnce() {
    const portRaw = $("tracePortFilter")?.value.trim() || "";
    const portNum = portRaw === "" ? void 0 : Number.parseInt(portRaw, 10);
    const { json } = await api("/api/trace/poll", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession?.session_id || void 0,
        after_seq: traceNextSeq,
        port_filter: Number.isFinite(portNum) ? portNum : void 0,
        limit: 200
      })
    });
    if (!json.ok || !json.data) return;
    const d = json.data;
    if (typeof d.next_seq === "number" && d.next_seq > traceNextSeq) traceNextSeq = d.next_seq;
    if (d.status) {
      $("traceStats").textContent = `${d.status.active ? "capturing" : "idle"} \xB7 ${d.status.total_bytes}B \xB7 ${d.status.total_packets} pkt${d.status.overflow_count ? ` \xB7 ovf=${d.status.overflow_count}` : ""}`;
    }
    const consoleEl = $("traceItmConsole");
    if (consoleEl && typeof d.itm_text === "string") {
      consoleEl.textContent = d.itm_text;
      consoleEl.scrollTop = consoleEl.scrollHeight;
    }
    const tbody = $("tracePacketBody");
    if (tbody && Array.isArray(d.events) && d.events.length) {
      for (const ev of d.events) {
        tbody.appendChild(el("tr", {}, [
          el("td", { text: String(ev.seq) }),
          el("td", { text: ev.kind }),
          el("td", { text: ev.port != null ? String(ev.port) : "\u2014" }),
          el("td", { text: ev.text || ev.raw_hex || "" })
        ]));
      }
      while (tbody.children.length > 300) {
        tbody.removeChild(tbody.firstChild);
      }
    }
  }
  async function startTrace() {
    if (!state.activeSession) {
      logEvent("Trace requires an active Live Debug session.", "error");
      return;
    }
    const config = readTraceConfig();
    const { json } = await api("/api/trace/start", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession.session_id,
        config
      })
    });
    if (!json.ok) {
      logEvent(`Trace start failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    traceActive = true;
    $("traceToggleBtn").textContent = "\u25A0 \u505C\u6B62 Trace";
    setBottomPanelOpen(true);
    activateTab("btab-trace");
    if (traceTimer === null) {
      traceTimer = window.setInterval(pollTraceOnce, 250);
    }
    await pollTraceOnce();
    logEvent(`SWO/ITM Trace started (${config.mode}, ${config.swo_baud_hz} Hz).`, "ok");
  }
  async function stopTrace() {
    if (state.activeSession) {
      await api("/api/trace/stop", {
        method: "POST",
        body: JSON.stringify({ session_id: state.activeSession.session_id })
      });
    }
    stopTracePolling();
    logEvent("SWO/ITM Trace stopped.");
  }
  async function clearTrace() {
    if (state.activeSession) {
      await api("/api/trace/clear", {
        method: "POST",
        body: JSON.stringify({ session_id: state.activeSession.session_id })
      });
    }
    traceNextSeq = 0;
    if ($("traceItmConsole")) $("traceItmConsole").textContent = "";
    if ($("tracePacketBody")) $("tracePacketBody").replaceChildren();
    if ($("traceStats")) $("traceStats").textContent = `${traceActive ? "capturing" : "idle"} \xB7 0B \xB7 0 pkt`;
  }
  function initTraceEvents() {
    $("traceToggleBtn")?.addEventListener("click", () => traceActive ? stopTrace() : startTrace());
    $("traceClearBtn")?.addEventListener("click", clearTrace);
  }

  // src/debug/svd.ts
  async function loadSvdTree(peripheral) {
    const meta = $("svdMeta");
    const sel = $("svdPeriphSelect");
    const projPath = state.project?.project_path || "";
    const target = state.activeTarget?.name || void 0;
    const device = state.activeTarget?.device || state.runConfig.chip.trim() || void 0;
    const { json } = await api("/api/svd/tree", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath || void 0,
        target,
        device,
        peripheral: peripheral || void 0
      })
    });
    if (!json.ok) {
      meta.textContent = json.error?.message || "\u672A\u627E\u5230 CMSIS-SVD \u6587\u4EF6\u3002";
      sel.replaceChildren();
      $("svdRegList").replaceChildren();
      return;
    }
    state.svdPath = json.data.svd_path;
    state.svdRegisters = json.data.registers || [];
    const baseName = state.svdPath.split(/[\\/]/).pop() || state.svdPath;
    meta.textContent = `SVD: ${baseName} (${(json.data.peripherals || []).length} \u5916\u8BBE)`;
    if (!peripheral) {
      sel.replaceChildren();
      for (const p of json.data.peripherals || []) {
        sel.appendChild(el("option", {
          value: p.name,
          text: `${p.name} (${p.register_count}) @ 0x${p.base_address.toString(16)}`
        }));
      }
      if (json.data.active_peripheral) sel.value = json.data.active_peripheral;
    }
    renderSvdRegisters();
  }
  function renderSvdRegisters() {
    const list = $("svdRegList");
    list.replaceChildren();
    const filter = $("svdFilterInput").value.trim().toLowerCase();
    const regs = state.svdRegisters.filter(
      (r) => !filter || r.name.toLowerCase().includes(filter) || (r.description || "").toLowerCase().includes(filter)
    );
    if (!regs.length) {
      list.appendChild(el("div", { class: "muted small", text: "\u65E0\u5339\u914D\u5BC4\u5B58\u5668\u3002" }));
      return;
    }
    for (const r of regs) {
      const key = `${r.peripheral}.${r.name}`;
      const valText = state.svdValues[key] || "\u2014";
      const header = el("div", { class: "section-row" }, [
        el("strong", { class: "mono small", text: r.name }),
        el("span", { class: "mono muted small", text: `0x${r.address.toString(16).padStart(8, "0")}` })
      ]);
      const actions = el("div", { class: "section-row" }, [
        el("span", { class: "mono small", text: `\u503C: ${valText}` }),
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: r.has_read_side_effect ? "\u526F\u4F5C\u7528\u963B\u6B62" : "\u8BFB\u53D6",
          disabled: !state.activeSession || r.has_read_side_effect ? "" : null,
          title: r.has_read_side_effect ? `readAction=${r.read_action}\uFF1A\u7981\u6B62\u81EA\u52A8\u8BFB\u53D6` : state.activeSession ? "\u901A\u8FC7 SWD \u5B89\u5168\u5355\u6B21\u8BFB\u53D6" : "\u8FDB\u5165 Live Debug \u540E\u53EF\u8BFB\u53D6",
          onclick: () => readSvdRegister(r)
        })
      ]);
      const card = el("div", { class: "svd-reg-card" }, [header]);
      if (r.has_read_side_effect) {
        card.appendChild(el("span", { class: "svd-badge-warn", text: `\u26A0 \u8BFB\u526F\u4F5C\u7528 (${r.read_action || "clear"})` }));
      }
      if (r.description) {
        card.appendChild(el("div", { class: "muted small", text: r.description }));
      }
      card.appendChild(actions);
      if ((r.fields || []).length) {
        const det = el("details", { class: "svd-field-list" }, [
          el("summary", { text: `${r.fields.length} \u4F4D\u57DF` })
        ]);
        for (const f of r.fields) {
          det.appendChild(el("div", {
            class: "mono",
            text: `[${f.bit_offset + f.bit_width - 1}:${f.bit_offset}] ${f.name}`
          }));
        }
        card.appendChild(det);
      }
      list.appendChild(card);
    }
  }
  async function readSvdRegister(reg) {
    if (!state.activeSession) return;
    const { json } = await api("/api/svd/read", {
      method: "POST",
      body: JSON.stringify({
        svd_path: state.svdPath,
        peripheral: reg.peripheral,
        register: reg.name
      })
    });
    const key = `${reg.peripheral}.${reg.name}`;
    if (!json.ok) {
      state.svdValues[key] = "BLOCKED";
      logEvent(`SVD read blocked for ${key}: ${json.error?.message || "error"}`, "error");
    } else {
      const val = json.data?.raw_value ?? json.data?.value;
      state.svdValues[key] = typeof val === "number" ? `0x${val.toString(16).padStart(8, "0")}` : JSON.stringify(val);
      logEvent(`SVD read ${key} = ${state.svdValues[key]}`, "ok");
    }
    renderSvdRegisters();
  }

  // src/terminal/terminal.ts
  var termState = {
    groups: [],
    panes: /* @__PURE__ */ new Map(),
    activeGroupId: null,
    activeTermId: null,
    ctxTermId: null,
    initialized: false,
    groupSeq: 1
  };
  function getXtermTheme() {
    const isLight = document.documentElement.getAttribute("data-theme") === "light";
    return isLight ? { background: "#f3f3f3", foreground: "#1e1e1e", cursor: "#0066b8", selectionBackground: "#add6ff" } : { background: "#181818", foreground: "#cccccc", cursor: "#4ec9b0", selectionBackground: "#264f78" };
  }
  function syncTerminalThemes() {
    const theme = getXtermTheme();
    for (const p of termState.panes.values()) {
      if (p.term) p.term.options.theme = theme;
    }
  }
  function fitPane(p) {
    if (!p?.fit || !p?.term || !p.hostEl?.isConnected) return;
    const rect = p.hostEl.getBoundingClientRect();
    if (rect.width < 20 || rect.height < 20) return;
    try {
      p.fit.fit();
      if (p.ws?.readyState === WebSocket.OPEN) {
        p.ws.send(JSON.stringify({ type: "resize", cols: p.term.cols, rows: p.term.rows }));
      }
    } catch {
    }
  }
  function fitAllVisiblePanes() {
    const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
    if (!ag) return;
    for (const tid of ag.panes) fitPane(termState.panes.get(tid));
  }
  function focusActiveTerminalInput() {
    if (!termState.activeTermId) return;
    termState.panes.get(termState.activeTermId)?.term?.focus();
  }
  async function openTerminalTab() {
    setBottomPanelOpen(true);
    activateTab("btab-terminal");
    if (!termState.initialized) {
      termState.initialized = true;
      await createTerminal("powershell", false);
    } else {
      requestAnimationFrame(fitAllVisiblePanes);
    }
  }
  function attachTermRuntime(p) {
    const hostEl = el("div", { class: "term-xterm-host" });
    p.hostEl = hostEl;
    if (typeof window.Terminal === "function" && typeof window.FitAddon?.FitAddon === "function") {
      const term = new window.Terminal({
        cursorBlink: true,
        fontFamily: '"Cascadia Code", "JetBrains Mono", Consolas, monospace',
        fontSize: 12,
        scrollback: 5e3,
        convertEol: false,
        theme: getXtermTheme()
      });
      const fit = new window.FitAddon.FitAddon();
      term.loadAddon(fit);
      p.term = term;
      p.fit = fit;
      term.attachCustomKeyEventHandler((ev) => {
        if (ev.type !== "keydown") return true;
        const mod = ev.ctrlKey || ev.metaKey;
        const code = ev.code;
        if (mod && ev.shiftKey && (code === "KeyF" || code === "KeyP" || code === "Digit5") || mod && ev.altKey && code === "KeyF" || mod && !ev.shiftKey && !ev.altKey && code === "KeyS" || code === "F7") {
          return false;
        }
        if (mod && ev.key.toLowerCase() === "c" && term.hasSelection()) {
          navigator.clipboard?.writeText(term.getSelection()).catch(() => {
          });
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
      ws.addEventListener("open", () => {
        requestAnimationFrame(() => fitPane(p));
      });
      ws.addEventListener("message", (ev) => {
        if (ev.data instanceof ArrayBuffer) {
          term.write(decoder.decode(new Uint8Array(ev.data), { stream: true }));
        } else if (typeof ev.data === "string") {
          term.write(ev.data);
        }
      });
      ws.addEventListener("close", () => {
        p.exited = true;
      });
      term.onData((data) => {
        if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "input", data }));
      });
      term.onResize(({ cols, rows }) => {
        if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "resize", cols, rows }));
      });
      let roTimer = null;
      const ro = new ResizeObserver(() => {
        clearTimeout(roTimer);
        roTimer = setTimeout(() => fitPane(p), 40);
      });
      ro.observe(hostEl);
      p.ro = ro;
    } else {
      hostEl.appendChild(el("pre", { class: "term-output mono", text: "xterm.js \u672A\u52A0\u8F7D\u3002" }));
    }
  }
  async function createTerminal(shell, splitIntoActiveGroup = false) {
    const chosenShell = shell === "cmd" ? "cmd" : "powershell";
    const cwd = state.project?.base_dir || void 0;
    const { json } = await api("/api/term/create", {
      method: "POST",
      body: JSON.stringify({ shell: chosenShell, cwd, cols: 100, rows: 24 })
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
  async function splitActiveTerminal(forceShell) {
    const active = termState.activeTermId ? termState.panes.get(termState.activeTermId) : null;
    const shell = forceShell || active?.shell || $("termShellPicker")?.value || "powershell";
    await createTerminal(shell, true);
  }
  async function clearTerminalPane(termId) {
    if (!termId) return;
    const p = termState.panes.get(termId);
    if (!p) return;
    p.term?.clear();
    await api("/api/term/clear", { method: "POST", body: JSON.stringify({ term_id: termId }) });
  }
  async function renameTerminalPane(termId) {
    if (!termId) return;
    const p = termState.panes.get(termId);
    if (!p) return;
    const next = window.prompt("\u91CD\u547D\u540D\u7EC8\u7AEF:", p.title);
    if (!next?.trim()) return;
    const { json } = await api("/api/term/rename", {
      method: "POST",
      body: JSON.stringify({ term_id: termId, title: next.trim() })
    });
    if (json.ok) {
      p.title = next.trim();
      renderTerminalUI();
    }
  }
  async function killTerminalPane(termId) {
    if (!termId) return;
    const p = termState.panes.get(termId);
    if (p) {
      try {
        p.ro?.disconnect();
      } catch {
      }
      try {
        p.ws?.close();
      } catch {
      }
      try {
        p.term?.dispose();
      } catch {
      }
      termState.panes.delete(termId);
    }
    await api("/api/term/kill", { method: "POST", body: JSON.stringify({ term_id: termId }) });
    termState.groups = termState.groups.map((g) => ({ ...g, panes: g.panes.filter((id) => id !== termId) })).filter((g) => g.panes.length > 0);
    if (!termState.groups.some((g) => g.id === termState.activeGroupId)) {
      termState.activeGroupId = termState.groups[0]?.id || null;
    }
    const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
    termState.activeTermId = ag?.panes[0] || null;
    renderTerminalUI();
    requestAnimationFrame(fitAllVisiblePanes);
  }
  function openTermContextMenu(termId, e) {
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
    } catch {
    }
  }
  function renderTerminalUI() {
    const panesWrap = $("termPanesContainer");
    const listWrap = $("termListSidebar");
    panesWrap.replaceChildren();
    listWrap.replaceChildren();
    const ag = termState.groups.find((g) => g.id === termState.activeGroupId);
    const activePane = termState.activeTermId ? termState.panes.get(termState.activeTermId) : null;
    $("termStatusLabel").textContent = activePane ? `${activePane.shell} \xB7 ConPTY \xB7 ${activePane.title} (${termState.panes.size} \u7EC8\u7AEF)` : "\u672A\u542F\u52A8\u7EC8\u7AEF";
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
            document.querySelectorAll(".term-pane").forEach((n) => n.classList.toggle("active", n.dataset.termId === tid));
            p.term?.focus();
          },
          oncontextmenu: (e) => openTermContextMenu(tid, e)
        }, [
          el("div", { class: "term-pane-head" }, [
            el("span", { class: "mono", text: p.shell === "cmd" ? "C:\\>" : ">_" }),
            el("span", { class: "term-pane-title mono", text: p.title, title: p.cwd }),
            el("button", { type: "button", class: "btn btn-xs", text: "\u25EB", title: "\u62C6\u5206\u6B64\u7EC8\u7AEF", onclick: (e) => {
              e.stopPropagation();
              termState.activeTermId = tid;
              splitActiveTerminal();
            } }),
            el("button", { type: "button", class: "btn btn-xs", text: "\u232B", title: "\u6E05\u5C4F", onclick: (e) => {
              e.stopPropagation();
              clearTerminalPane(tid);
            } }),
            el("button", { type: "button", class: "btn btn-xs", text: "\xD7", title: "\u7EC8\u6B62", onclick: (e) => {
              e.stopPropagation();
              killTerminalPane(tid);
            } })
          ]),
          p.hostEl
        ]);
        panesWrap.appendChild(paneEl);
        if (p.term && !p.opened) {
          p.term.open(p.hostEl);
          p.opened = true;
        }
      }
      requestAnimationFrame(fitAllVisiblePanes);
    } else {
      panesWrap.appendChild(el("div", { class: "muted small", style: "padding:12px", text: "\u65E0\u6D3B\u52A8\u7EC8\u7AEF\u3002\u70B9\u51FB\u201C+ \u65B0\u5EFA\u201D\u542F\u52A8 PowerShell \u6216 CMD\uFF08ConPTY \u771F\u4F2A\u7EC8\u7AEF\uFF09\u3002" }));
    }
    for (const g of termState.groups) {
      g.panes.forEach((tid, idx) => {
        const p = termState.panes.get(tid);
        if (!p) return;
        const isChild = g.panes.length > 1 && idx > 0;
        const prefix = isChild ? idx === g.panes.length - 1 ? "\u2514 " : "\u251C " : "";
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
          oncontextmenu: (e) => openTermContextMenu(tid, e)
        }, [
          el("span", { class: "mono muted", text: prefix + (p.shell === "cmd" ? "cmd" : "ps") }),
          el("span", { class: "term-list-name mono", text: p.title, title: `${p.shell} \u2014 ${p.cwd}` }),
          el("button", { type: "button", class: "btn btn-xs", text: "\xD7", title: "\u7EC8\u6B62", onclick: (e) => {
            e.stopPropagation();
            killTerminalPane(tid);
          } })
        ]);
        listWrap.appendChild(item);
      });
    }
  }
  function initTerminal() {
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
        const cmd = btn.dataset.termCmd;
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

  // src/core/shell.ts
  function syncDebugModeUi() {
    const mode = state.debugStartMode === "halt" ? "halt" : "live";
    const active = Boolean(state.activeSession);
    const label = active ? "\u9000\u51FA\u8C03\u8BD5" : mode === "halt" ? "\u505C\u673A\u8C03\u8BD5" : "\u4E0D\u505C\u673A\u8C03\u8BD5";
    const title = active ? "\u9000\u51FA\u8C03\u8BD5 (Ctrl+F5)" : `\u5F00\u59CB\u8C03\u8BD5 - ${mode === "halt" ? "\u505C\u673A\u8C03\u8BD5" : "\u4E0D\u505C\u673A\u8C03\u8BD5"} (Ctrl+F5)`;
    if ($("debugLabel")) $("debugLabel").textContent = label;
    if ($("debugToggleBtn")) {
      $("debugToggleBtn").title = title;
      $("debugToggleBtn").setAttribute("aria-pressed", String(active));
    }
    const liveChk = $("debugModeLiveBtn")?.querySelector(".dbg-mode-check");
    const haltChk = $("debugModeHaltBtn")?.querySelector(".dbg-mode-check");
    if (liveChk) liveChk.textContent = mode === "live" ? "\u2713" : "";
    if (haltChk) haltChk.textContent = mode === "halt" ? "\u2713" : "";
    const sel = $("opt_live_debug_mode");
    if (sel) sel.value = mode;
  }
  function setDebugMode(active, session) {
    const entering = active && !state.activeSession;
    state.activeSession = session || null;
    setMonacoDebugContext(active);
    document.body.dataset.debug = active ? "true" : "false";
    $("debugSidebar").hidden = !active;
    if (entering) {
      updateRunControls();
      document.body.classList.remove("debug-sidebar-open");
      activateTab("rtab-w1");
      $("dbgModeBadge").textContent = "\u8FDE\u63A5\u4E2D\u2026";
    }
    syncDebugModeUi();
    if (!active) $("modeBadge").textContent = "EDIT";
    $("haltStatus").textContent = `Halt: ${session?.halt_call_count ?? 0}`;
    $("probeStatus").textContent = active ? `Probe: ${session.probe_serial}` : "Probe: \u2014";
    if (session?.identity_source) {
      $("identityStatus").textContent = `ID: ${session.identity_source}`;
      $("identityStatus").hidden = false;
    } else {
      $("identityStatus").hidden = true;
    }
    if (!active) {
      stopPolling();
      stopTracePolling();
      resetLiveImpactPromptState();
      state.haltedPcLocation = null;
      state.lastDebugSnapshot = null;
      state.selectedFrameIndex = 0;
      state.expandedFrames = /* @__PURE__ */ new Set([0]);
      state.editingWatch = null;
      state.prevRegisters = null;
      state.prevMemoryDump = null;
      state.boundBreakpoints = [];
      syncEditorDecorations();
    }
    syncPeriodicDebugTimer();
  }
  function toggleBottomPanel() {
    const next = document.body.dataset.panelOpen === "false";
    setBottomPanelOpen(next);
  }
  function toggleSidebar(show = !document.querySelector(".left-sidebar").offsetWidth) {
    document.body.classList.toggle("sidebar-hidden", !show);
    document.body.classList.toggle("debug-sidebar-open", show);
  }
  function initActivityBar() {
    document.querySelector(".center-area").addEventListener("pointerdown", () => {
      document.body.classList.remove("debug-sidebar-open");
    });
    document.querySelectorAll(".act-btn").forEach((btn) => {
      btn.addEventListener("click", (event) => {
        if (event.isTrusted && btn.classList.contains("active")) {
          toggleSidebar();
          return;
        }
        toggleSidebar(true);
        document.querySelectorAll(".act-btn").forEach((b) => b.classList.remove("active"));
        btn.classList.add("active");
        const target = btn.dataset.side;
        document.querySelectorAll(".side-view").forEach((v) => {
          v.hidden = v.id !== target;
        });
        if (target === "side-git") loadGitStatus();
        if (target === "side-svd") loadSvdTree();
        if (target === "side-scope") void loadScopeSymbols(true);
      });
    });
  }
  function initSplitter(kind) {
    const grip = $(kind + "Resize");
    if (!grip) return;
    const pane = grip.parentElement;
    const isVertical = kind !== "panel";
    const property = "--" + kind + "-size";
    const size = () => isVertical ? pane.offsetWidth : pane.offsetHeight;
    const position = (e) => kind === "sidebar" ? e.clientX : kind === "watch" ? -e.clientX : -e.clientY;
    const resize = (pixels) => {
      document.body.style.setProperty(property, pixels + "px");
    };
    let origin = 0;
    const stopDrag = () => grip.classList.remove("dragging");
    grip.onpointerdown = (e) => {
      if (!e.isPrimary || e.button !== 0) return;
      origin = size() - position(e);
      grip.classList.add("dragging");
      grip.setPointerCapture(e.pointerId);
    };
    grip.onpointermove = (e) => {
      if (grip.hasPointerCapture(e.pointerId)) resize(origin + position(e));
    };
    grip.onpointerup = stopDrag;
    grip.onpointercancel = stopDrag;
    grip.onlostpointercapture = stopDrag;
    grip.ondblclick = () => {
      document.body.style.removeProperty(property);
    };
    grip.onkeydown = (e) => {
      const grow = kind === "sidebar" ? "ArrowRight" : kind === "watch" ? "ArrowLeft" : "ArrowUp";
      const shrink = kind === "sidebar" ? "ArrowLeft" : kind === "watch" ? "ArrowRight" : "ArrowDown";
      if (e.key !== grow && e.key !== shrink) return;
      e.preventDefault();
      resize(size() + (e.key === grow ? 24 : -24));
    };
  }
  function initTabs() {
    initSplitter("sidebar");
    initSplitter("watch");
    initSplitter("panel");
    document.querySelectorAll(".tabs").forEach((group) => {
      const tabs = Array.from(
        group.querySelectorAll(
          ':scope > div > [role="tab"], :scope > [role="tablist"] > [role="tab"], :scope > .bottom-tab-header > [role="tablist"] > [role="tab"]'
        )
      );
      const panels = Array.from(
        group.querySelectorAll(
          ':scope > [role="tabpanel"], :scope > .right-tab-content > [role="tabpanel"], :scope > .opt-panels-body > [role="tabpanel"], :scope > .find-panels-body > [role="tabpanel"]'
        )
      );
      const select = (tab) => {
        tabs.forEach((t2) => {
          const active = t2 === tab;
          t2.setAttribute("aria-selected", active ? "true" : "false");
          t2.setAttribute("tabindex", active ? "0" : "-1");
        });
        panels.forEach((p) => {
          const match = p.getAttribute("aria-labelledby") === tab.id;
          p.hidden = !match;
          if (match) p.setAttribute("tabindex", "0");
          else p.removeAttribute("tabindex");
        });
        if (group.closest("#bottomDrawer")) {
          $("clearOutputBtn").hidden = tab.id !== "btab-output";
          $("buildOutputStatus").hidden = tab.id !== "btab-output";
        }
        if (tab.closest(".bottom-tab-header, .right-tabs")) tab.scrollIntoView({ block: "nearest", inline: "nearest" });
        if (tab.id === "btab-disasm" && state.activeSession) refreshDisassembly();
        if (tab.id === "btab-memory" && state.activeSession) refreshMemoryDump();
        if (group.classList.contains("right-tabs")) {
          const titleEl = $("debugSidebarTitle");
          titleEl.textContent = tab.id.startsWith("rtab-w") ? "Live " + tab.textContent : tab.textContent;
        }
      };
      tabs.forEach((t2, idx) => {
        t2.addEventListener("click", () => select(t2));
        t2.addEventListener("keydown", (e) => {
          if (e.key === "ArrowRight") {
            const n = tabs[(idx + 1) % tabs.length];
            select(n);
            n.focus();
          } else if (e.key === "ArrowLeft") {
            const p = tabs[(idx - 1 + tabs.length) % tabs.length];
            select(p);
            p.focus();
          }
        });
      });
    });
  }
  function initDialogClosedByFallback() {
    if ("closedBy" in HTMLDialogElement.prototype) return;
    const outside = (e, dialog) => {
      const r = dialog.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
      let pressedOutside = false;
      dialog.addEventListener("pointerdown", (e) => {
        pressedOutside = outside(e, dialog);
      });
      dialog.addEventListener("pointerup", (e) => {
        if (pressedOutside && outside(e, dialog)) dialog.close();
      });
    }
  }
  function initTheme() {
    const saved = localStorage.getItem("mcu-ide-theme");
    if (saved === "light" || saved === "dark") document.documentElement.setAttribute("data-theme", saved);
    $("themeToggleBtn").addEventListener("click", () => {
      const cur = document.documentElement.getAttribute("data-theme") || "dark";
      const next = cur === "dark" ? "light" : "dark";
      document.documentElement.setAttribute("data-theme", next);
      localStorage.setItem("mcu-ide-theme", next);
      syncMonacoTheme();
      syncTerminalThemes();
      syncFileIconColorScheme();
      window.__mcuOnScopeThemeChange?.();
    });
    window.matchMedia?.("(prefers-color-scheme: light)").addEventListener?.("change", () => {
      syncMonacoTheme();
      syncFileIconColorScheme();
    });
  }
  async function loadDoctor() {
    const { json } = await api("/api/doctor");
    const probes = Array.isArray(json.probes) ? json.probes : [];
    state.availableProbes = probes.map((p) => ({ serial: p.serial, identifier: p.identifier }));
    const sel = $("opt_live_probe");
    if (sel) {
      sel.replaceChildren();
      probes.forEach((p) => {
        sel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
      });
      sel.appendChild(el("option", { value: "sim-ide", text: "Simulated STM32H723 (sim-ide)" }));
    }
    logEvent(`Doctor ready. UV4=${json.tools?.UV4 || "MISSING"}, probes=${probes.length}`);
  }
  function showDiagBanner(text, isWarn, actionLabel, onAction, extraActions) {
    const banner = $("editorDiagBanner");
    delete banner.dataset.kind;
    banner.className = isWarn ? "diag-banner warn small" : "diag-banner small";
    $("editorDiagText").textContent = text;
    const extra = document.getElementById("editorDiagExtraActions");
    if (extra) {
      extra.replaceChildren();
      if (Array.isArray(extraActions)) {
        for (const item of extraActions) {
          extra.appendChild(el("button", {
            type: "button",
            class: item.primary ? "btn btn-xs btn-primary" : "btn btn-xs",
            text: item.label,
            onclick: item.onClick
          }));
        }
      }
    }
    const act = $("editorDiagAction");
    if (actionLabel && typeof onAction === "function") {
      act.textContent = actionLabel;
      act.onclick = onAction;
      act.hidden = false;
    } else {
      act.hidden = true;
      act.onclick = null;
    }
    banner.hidden = false;
  }
  var mcpCopyWired = false;
  var lastMcpInfo = {};
  function wireMcpCopyButtons() {
    if (mcpCopyWired) return;
    mcpCopyWired = true;
    const bind = (btnId, getter, label) => {
      const btn = document.getElementById(btnId);
      if (!btn) return;
      btn.addEventListener("click", async () => {
        const text = getter();
        if (!text) return;
        try {
          await navigator.clipboard.writeText(text);
          const orig = btn.textContent || label;
          btn.textContent = "\u5DF2\u590D\u5236";
          window.setTimeout(() => {
            btn.textContent = orig;
          }, 1200);
        } catch {
          const ta = document.createElement("textarea");
          ta.value = text;
          ta.style.position = "fixed";
          ta.style.opacity = "0";
          document.body.appendChild(ta);
          ta.select();
          document.execCommand("copy");
          document.body.removeChild(ta);
        }
      });
    };
    bind("mcpCopyAgyBtn", () => lastMcpInfo.agy_add_cmd || "", "\u590D\u5236 agy \u547D\u4EE4");
    bind("mcpCopyJsonBtn", () => lastMcpInfo.mcp_json || "", "\u590D\u5236 MCP JSON");
    bind("mcpCopyPromptBtn", () => lastMcpInfo.connect_prompt || "", "\u590D\u5236\u8FDE\u63A5\u63D0\u793A\u8BCD");
  }
  async function refreshMcpInfo() {
    wireMcpCopyButtons();
    const pipeEl = document.getElementById("mcpPipeLabel");
    const prevEl = document.getElementById("mcpPromptPreview");
    if (!pipeEl && !prevEl) return;
    const { json } = await api("/api/mcp/info");
    if (!json.ok || !json.data) return;
    lastMcpInfo = json.data;
    if (pipeEl) pipeEl.textContent = json.data.pipe_name ? `(${json.data.pipe_name})` : "";
    if (prevEl) {
      prevEl.textContent = `${json.data.agy_add_cmd || ""}

${json.data.connect_prompt || ""}`;
    }
  }
  async function refreshGrants() {
    void refreshMcpInfo();
    const { json } = await api("/api/auth/grants");
    const tbody = $("authTableBody");
    tbody.replaceChildren();
    for (const g of json.ok && Array.isArray(json.data) ? json.data : []) {
      const actions = el("td", {});
      if (g.status === "pending") {
        actions.append(
          el("button", {
            type: "button",
            class: "btn btn-xs btn-primary",
            text: "\u6279\u51C6",
            style: "margin-right:4px",
            onclick: async () => {
              await api("/api/auth/approve", { method: "POST", body: JSON.stringify({ grant_id: g.grant_id }) });
              refreshGrants();
            }
          }),
          el("button", {
            type: "button",
            class: "btn btn-xs btn-danger",
            text: "\u62D2\u7EDD",
            onclick: async () => {
              await api("/api/auth/deny", { method: "POST", body: JSON.stringify({ grant_id: g.grant_id }) });
              refreshGrants();
            }
          })
        );
      } else actions.textContent = "\u2014";
      let detailText = JSON.stringify(g.operation);
      if (g.operation?.kind === "flash") {
        const sha = (g.operation.elf_sha256 || "").slice(0, 12);
        const ranges = (g.operation.erase_ranges || []).map(([s, e]) => `0x${s.toString(16)}..0x${e.toString(16)}`).join(",");
        detailText = `FLASH ${g.operation.chip || ""} -> ${g.probe_serial} | sha256=${sha}\u2026 | ${g.operation.erase_mode || "erase_sectors"} | verify=${g.operation.verify} | ${ranges}`;
      }
      tbody.appendChild(el("tr", {}, [
        el("td", { class: "mono", text: g.grant_id }),
        el("td", { text: g.requested_by }),
        el("td", { class: "mono small", text: detailText }),
        el("td", { text: g.status }),
        actions
      ]));
    }
  }
  function positionMenuFallback(popover, trigger) {
    if (CSS.supports("position-area", "block-end")) return;
    const r = trigger.getBoundingClientRect();
    popover.style.left = `${Math.max(4, Math.min(r.left, window.innerWidth - 220))}px`;
    popover.style.top = `${Math.max(4, r.bottom + 2)}px`;
  }
  function closeAllMenus() {
    document.querySelectorAll(".menu-popover").forEach((m) => {
      try {
        if (m.matches(":popover-open")) m.hidePopover();
      } catch {
      }
    });
  }

  // src/commands/palette.ts
  function openPalette(prefix = "") {
    const dlg = $("paletteDialog");
    $("paletteInput").value = prefix;
    renderPaletteItems();
    dlg.showModal();
    $("paletteInput").focus();
  }
  async function renderPaletteItems() {
    const raw = $("paletteInput").value.trim();
    const cmdOnly = raw.startsWith(">");
    const symOnly = raw.startsWith("@");
    const q = (cmdOnly || symOnly ? raw.slice(1) : raw).trim().toLowerCase();
    const items2 = [];
    if (symOnly) {
      const tab = state.openTabs.find((t2) => t2.path === state.activeTabPath);
      if (tab) {
        const { json } = await api("/api/lang/file_symbols", {
          method: "POST",
          body: JSON.stringify({ file: tab.path, content: tab.content })
        });
        for (const s of json.ok && Array.isArray(json.data) ? json.data : []) {
          if (!q || s.name.toLowerCase().includes(q)) {
            items2.push({ kind: s.kind.toUpperCase(), label: s.name, hint: `Ln ${s.line}`, run: () => jumpToLine(s.line) });
          }
        }
      }
    } else {
      for (const c of commandRegistry.listCommands()) {
        const fullLabel = c.category ? `${c.category}: ${c.title}` : c.title;
        if (!q || fullLabel.toLowerCase().includes(q) || c.id.toLowerCase().includes(q)) {
          items2.push({ kind: "CMD", label: fullLabel, hint: c.shortcut || "", run: () => commandRegistry.execute(c.id) });
        }
      }
      if (!cmdOnly) {
        for (const f of state.activeTarget?.files || []) {
          const base = f.path.split(/[\\/]/).pop() || f.path;
          if (!q || base.toLowerCase().includes(q) || f.group.toLowerCase().includes(q)) {
            items2.push({ kind: "FILE", label: base, hint: f.group, run: () => openEditorFile(f.resolved_path, null, null) });
          }
        }
        for (const v of state.symbolsCache.slice(0, 80)) {
          if (!q || v.name.toLowerCase().includes(q)) {
            items2.push({
              kind: "SYM",
              label: v.name,
              hint: v.address != null ? `0x${v.address.toString(16)} \u2192 W1` : "W1",
              run: () => addWatch(1, v)
            });
          }
        }
      }
    }
    state.paletteItems = items2.slice(0, 40);
    state.paletteIndex = 0;
    const box = $("paletteResults");
    box.replaceChildren();
    state.paletteItems.forEach((item, idx) => {
      const labelContent = item.kind === "FILE" ? el("span", { style: "display:inline-flex;align-items:center;gap:6px;min-inline-size:0" }, [
        createFileIcon(item.label),
        el("span", { text: item.label })
      ]) : el("span", { text: `[${item.kind}] ${item.label}` });
      box.appendChild(el("button", {
        type: "button",
        class: idx === 0 ? "palette-item active" : "palette-item",
        role: "option",
        onclick: () => {
          $("paletteDialog").close();
          item.run();
        }
      }, [
        labelContent,
        el("span", { class: "muted small mono", text: item.hint })
      ]));
    });
  }
  function highlightPaletteIndex(idx) {
    const btns = Array.from($("paletteResults").querySelectorAll(".palette-item"));
    if (!btns.length) return;
    state.paletteIndex = (idx + btns.length) % btns.length;
    btns.forEach((b, i) => b.classList.toggle("active", i === state.paletteIndex));
    btns[state.paletteIndex].scrollIntoView({ block: "nearest" });
  }

  // src/editor/find.ts
  function isFindDialogOpen() {
    const dlg = $("findDialog");
    return Boolean(dlg?.matches?.(":popover-open") || dlg?.hasAttribute("open"));
  }
  function showFindDialog() {
    const dlg = $("findDialog");
    if (typeof dlg.showPopover === "function") {
      if (!dlg.matches(":popover-open")) dlg.showPopover();
    } else if (!dlg.hasAttribute("open")) {
      dlg.show();
    }
  }
  function hideFindDialog() {
    const dlg = $("findDialog");
    if (typeof dlg.hidePopover === "function" && dlg.matches(":popover-open")) {
      dlg.hidePopover();
    } else if (dlg.hasAttribute("open")) {
      dlg.close();
    }
  }
  function recordFindHistory(q) {
    if (!q) return;
    state.findHistory = [q, ...state.findHistory.filter((x) => x !== q)].slice(0, 15);
    const dl = $("findHistoryList");
    dl.replaceChildren();
    for (const item of state.findHistory) dl.appendChild(el("option", { value: item }));
  }
  function getSelectedOrWordQuery() {
    const monacoEditor2 = getMonacoEditor();
    const model = monacoEditor2?.getModel();
    const sel = monacoEditor2?.getSelection();
    if (model && sel && !sel.isEmpty()) {
      const text = model.getValueInRange(sel);
      if (text && text.length <= 120 && !text.includes("\n")) return text;
    }
    return getCaretContext().symbol || "";
  }
  function openFindInFilesDialog() {
    const seed = getSelectedOrWordQuery();
    const input = $("fifFindWhat");
    if (seed && input) input.value = seed;
    showFindDialog();
    if (input) {
      input.focus();
      input.select();
    }
  }
  function buildJsSearchRegex(query, matchCase, wholeWord, useRegex) {
    const escaped = useRegex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const pat = wholeWord ? `\\b(?:${escaped})\\b` : escaped;
    return new RegExp(pat, matchCase ? "g" : "gi");
  }
  function renderFindResults(data) {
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
        })
      }, [
        el("span", { class: "find-loc", text: loc })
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
  function searchLocalTabs(tabs, q, fileTypes, lookLabel, matchCase, wholeWord, useRegex) {
    const re = buildJsSearchRegex(q, matchCase, wholeWord, useRegex);
    const matches = [];
    const matchedFiles = /* @__PURE__ */ new Set();
    for (const t2 of tabs) {
      const lines = t2.content.split(/\r?\n/);
      for (let i = 0; i < lines.length; i++) {
        re.lastIndex = 0;
        const m = re.exec(lines[i]);
        if (m) {
          matches.push({
            file: t2.path,
            line: i + 1,
            column: m.index + 1,
            length: m[0].length,
            line_text: lines[i]
          });
          matchedFiles.add(t2.path);
          if (matches.length >= 1e3) break;
        }
      }
      if (matches.length >= 1e3) break;
    }
    const flags = [];
    if (matchCase) flags.push("Match case");
    if (wholeWord) flags.push("Whole word");
    if (useRegex) flags.push("Regular expression");
    const flagPart = flags.length ? `${flags.join(", ")}, ` : "";
    return {
      header: `Find all "${q}", ${flagPart}${lookLabel}, "${fileTypes || "*.*"}"`,
      footer: `Matching lines: ${matches.length}    Matching files: ${matchedFiles.size}    Total files searched: ${tabs.length}`,
      matches
    };
  }
  async function runFindAllInFiles(forceLookIn) {
    const q = $("fifFindWhat").value;
    if (!q) {
      $("fifStatus").textContent = "\u8BF7\u8F93\u5165\u67E5\u627E\u5185\u5BB9";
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
      const tabs = lookIn === "current_document" ? state.openTabs.filter((t2) => t2.path === state.activeTabPath) : state.openTabs;
      if (!tabs.length) {
        $("fifStatus").textContent = "\u5F53\u524D\u65E0\u6253\u5F00\u6587\u4EF6";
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
          useRegex
        );
        renderFindResults(res);
        $("fifStatus").textContent = `${res.matches.length} matches`;
      } catch (err) {
        $("fifStatus").textContent = `\u6B63\u5219\u9519\u8BEF: ${err.message}`;
      }
      return;
    }
    const projPath = state.project?.project_path;
    if (!projPath) {
      $("fifStatus").textContent = "\u8BF7\u5148\u6253\u5F00\u5DE5\u7A0B";
      return;
    }
    $("fifStatus").textContent = "\u641C\u7D22\u4E2D\u2026";
    const { json } = await api("/api/project/search", {
      method: "POST",
      body: JSON.stringify({
        project_path: projPath,
        target: state.activeTarget?.name || void 0,
        query: q,
        file_types: fileTypes,
        look_in: lookIn,
        include_subfolders: includeSubfolders,
        match_case: matchCase,
        whole_word: wholeWord,
        use_regex: useRegex
      })
    });
    if (!json.ok) {
      $("fifStatus").textContent = json.error?.message || "\u641C\u7D22\u5931\u8D25";
      return;
    }
    renderFindResults(json.data);
    $("fifStatus").textContent = `${json.data.matching_lines} lines / ${json.data.matching_files} files`;
  }
  function initFindEvents() {
    $("findDialog")?.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        hideFindDialog();
      }
    }, true);
    $("findCloseBtn").addEventListener("click", hideFindDialog);
    $("fifLookIn").addEventListener("change", (e) => {
      $("fifSubfolders").disabled = e.target.value !== "project_folder";
    });
    $("fifFindAllBtn").addEventListener("click", () => {
      runFindAllInFiles();
      hideFindDialog();
    });
    $("fifFindWhat").addEventListener("keydown", (e) => {
      if (!e.isComposing && e.key === "Enter") {
        e.preventDefault();
        runFindAllInFiles();
        hideFindDialog();
      }
    });
    const handle = $("findDragHandle");
    const dlg = $("findDialog");
    let dragging = false;
    let offX = 0;
    let offY = 0;
    handle.addEventListener("pointerdown", (e) => {
      if (e.target.closest("button")) return;
      const r = dlg.getBoundingClientRect();
      dragging = true;
      offX = e.clientX - r.left;
      offY = e.clientY - r.top;
      dlg.style.insetInlineEnd = "auto";
      dlg.style.left = `${r.left}px`;
      dlg.style.top = `${r.top}px`;
      handle.setPointerCapture(e.pointerId);
    });
    handle.addEventListener("pointermove", (e) => {
      if (!dragging) return;
      const maxX = Math.max(0, window.innerWidth - dlg.offsetWidth);
      const maxY = Math.max(0, window.innerHeight - 40);
      dlg.style.left = `${Math.min(maxX, Math.max(0, e.clientX - offX))}px`;
      dlg.style.top = `${Math.min(maxY, Math.max(0, e.clientY - offY))}px`;
    });
    const stopDrag = (e) => {
      if (!dragging) return;
      dragging = false;
      try {
        handle.releasePointerCapture(e.pointerId);
      } catch {
      }
    };
    handle.addEventListener("pointerup", stopDrag);
    handle.addEventListener("pointercancel", stopDrag);
  }

  // src/project/migrate.ts
  var currentStep = 1;
  var lastPreview = null;
  function setStep(step) {
    currentStep = step;
    $("wizStep1").hidden = step !== 1;
    $("wizStep2").hidden = step !== 2;
    $("wizStep3").hidden = step !== 3;
    $("wizStepInd1").className = step === 1 ? "wizard-step active" : "wizard-step";
    $("wizStepInd2").className = step === 2 ? "wizard-step active" : "wizard-step";
    $("wizStepInd3").className = step === 3 ? "wizard-step active" : "wizard-step";
    $("migBackBtn").hidden = step !== 2;
    $("migNextBtn").hidden = step !== 1;
    $("migExportBtn").hidden = step !== 2;
  }
  function openMigrateWizard() {
    const projPath = state.project?.project_path || "";
    if (!projPath || !projPath.toLowerCase().endsWith(".uvprojx")) {
      logEvent("\u8BF7\u5148\u6253\u5F00\u4E00\u4E2A Keil .uvprojx \u5DE5\u7A0B\u518D\u8FD0\u884C\u5BFC\u51FA\u5411\u5BFC\u3002", "error");
      return;
    }
    const dlg = $("migrateDialog");
    if (!dlg) return;
    $("migSourceInput").value = projPath;
    const tSel = $("migTargetSelect");
    tSel.replaceChildren();
    for (const t2 of state.project.targets || []) {
      const opt = el("option", { value: t2.name, text: t2.name });
      if (state.activeTarget?.name === t2.name) opt.selected = true;
      tSel.appendChild(opt);
    }
    const baseDir = (state.project.base_dir || "").replace(/[\\/]+$/, "");
    const defaultOut = baseDir ? `${baseDir}\\cmake_export` : "";
    $("migOutDirInput").value = defaultOut;
    $("migStatus").textContent = "";
    lastPreview = null;
    setStep(1);
    dlg.showModal();
  }
  function readMigrateOptions() {
    return {
      generator: $("migGeneratorSelect").value || "Ninja",
      emit_arm_gcc_flags: $("migArmFlagsChk").checked,
      overwrite: $("migOverwriteChk").checked
    };
  }
  async function runPreview() {
    const uvprojx_path = $("migSourceInput").value.trim();
    const target = $("migTargetSelect").value || void 0;
    const out_dir = $("migOutDirInput").value.trim();
    if (!out_dir) {
      $("migStatus").textContent = "\u8BF7\u586B\u5199\u8F93\u51FA\u76EE\u5F55\u3002";
      return;
    }
    $("migStatus").textContent = "\u6B63\u5728\u5206\u6790\u5E76\u751F\u6210\u9884\u89C8\u2026";
    const { json } = await api("/api/project/migrate/preview", {
      method: "POST",
      body: JSON.stringify({ uvprojx_path, target, out_dir, options: readMigrateOptions() })
    });
    if (!json.ok) {
      $("migStatus").textContent = `\u9884\u89C8\u5931\u8D25: ${json.error?.message || "error"}`;
      return;
    }
    lastPreview = json.data;
    const rep = lastPreview.report;
    const exist = lastPreview.existing_files || [];
    $("migPreviewSummary").replaceChildren(
      el("span", { class: "migrate-badge-ok", text: `\u81EA\u52A8\u6620\u5C04: ${rep.auto_mapped.length}` }),
      " \xB7 ",
      el("span", { class: "migrate-badge-warn", text: `\u9700\u4EBA\u5DE5\u590D\u6838: ${rep.manual_review.length}` }),
      " \xB7 ",
      el("span", { class: "migrate-badge-err", text: `\u963B\u585E\u9879: ${rep.blocking.length}` }),
      exist.length ? el("div", { class: "sev-error", text: `\u8F93\u51FA\u76EE\u5F55\u5DF2\u5B58\u5728: ${exist.join(", ")}` }) : null
    );
    $("migPreviewCmake").textContent = lastPreview.cmake_lists || "";
    $("migPreviewPresets").textContent = lastPreview.cmake_presets || "";
    const issues = $("migIssuesList");
    issues.replaceChildren();
    for (const b of rep.blocking || []) {
      issues.appendChild(el("div", { class: "seg-item small" }, [
        el("span", { class: "migrate-badge-err", text: "[\u963B\u585E] " }),
        el("strong", { class: "mono", text: b.item }),
        el("div", { class: "muted", text: b.detail })
      ]));
    }
    for (const m of rep.manual_review || []) {
      issues.appendChild(el("div", { class: "seg-item small" }, [
        el("span", { class: "migrate-badge-warn", text: "[\u590D\u6838] " }),
        el("strong", { class: "mono", text: m.item }),
        el("div", { class: "muted", text: m.detail })
      ]));
    }
    $("migStatus").textContent = "\u9884\u89C8\u5B8C\u6210\uFF08\u5C1A\u672A\u5199\u5165\u78C1\u76D8\uFF09\u3002";
    setStep(2);
  }
  async function runExport() {
    const uvprojx_path = $("migSourceInput").value.trim();
    const target = $("migTargetSelect").value || void 0;
    const out_dir = $("migOutDirInput").value.trim();
    $("migStatus").textContent = "\u6B63\u5728\u5BFC\u51FA CMake \u5DE5\u7A0B\u2026";
    const { json } = await api("/api/project/migrate", {
      method: "POST",
      body: JSON.stringify({ uvprojx_path, target, out_dir, options: readMigrateOptions() })
    });
    if (!json.ok) {
      $("migStatus").textContent = `\u5BFC\u51FA\u5931\u8D25: ${json.error?.message || "error"}`;
      logEvent(`Migrate failed: ${json.error?.message || "error"}`, "error");
      return;
    }
    lastPreview = json.data;
    const rep = lastPreview.report;
    $("migResultSummary").replaceChildren(
      el("strong", { text: rep.succeeded ? "\u5BFC\u51FA\u6210\u529F (READY)" : `\u5DF2\u5BFC\u51FA\u811A\u624B\u67B6\uFF08\u5B58\u5728 ${rep.blocking.length} \u4E2A\u963B\u585E\u9879\uFF0C\u9700\u4EBA\u5DE5\u5904\u7406\uFF09` }),
      el("div", { class: "mono muted", text: rep.out_dir })
    );
    const cl = $("migChecklist");
    cl.replaceChildren();
    for (const item of rep.verification_checklist || []) {
      cl.appendChild(el("div", { class: "seg-item small", text: `\u2610 ${item}` }));
    }
    $("migStatus").textContent = "\u5DF2\u5199\u5165 CMakeLists.txt\u3001CMakePresets.json\u3001migration_report.{json,md}\u3002";
    logEvent(`Exported CMake scaffold to ${rep.out_dir}`, "ok");
    setStep(3);
  }
  function initMigrateEvents() {
    $("openMigrateBtn")?.addEventListener("click", openMigrateWizard);
    $("migBackBtn")?.addEventListener("click", () => setStep(1));
    $("migNextBtn")?.addEventListener("click", runPreview);
    $("migExportBtn")?.addEventListener("click", runExport);
    $("migCloseBtn")?.addEventListener("click", () => $("migrateDialog").close());
    $("migOpenCmakeBtn")?.addEventListener("click", async () => {
      const outDir = lastPreview?.report?.out_dir;
      if (!outDir) return;
      $("migrateDialog").close();
      await inspectProject(outDir);
    });
    $("migOpenReportBtn")?.addEventListener("click", async () => {
      const outDir = lastPreview?.report?.out_dir;
      if (!outDir) return;
      $("migrateDialog").close();
      await openEditorFile(`${outDir}\\migration_report.md`, 1, null, true);
    });
  }

  // src/commands/registerAll.ts
  function registerAllCommands() {
    const sideSwitch = (id) => document.querySelector(`[data-side="${id}"]`)?.click();
    const bottomSwitch = (id) => {
      setBottomPanelOpen(true);
      activateTab(id);
    };
    const cmds = [
      // File
      {
        id: "file.new",
        category: "File",
        title: "New File\u2026",
        shortcut: "Ctrl+N",
        run: () => openNewFileDialog()
      },
      { id: "file.open", category: "File", title: "Open Project\u2026", run: () => openNativeDialog("project") },
      { id: "file.openProject", category: "File", title: "Open Project\u2026", run: () => openNativeDialog("project") },
      { id: "file.openFile", category: "File", title: "Open File\u2026", shortcut: "Ctrl+O", run: () => openNativeDialog("file") },
      { id: "file.save", category: "File", title: "Save All Modified", shortcut: "Ctrl+S", run: () => saveAllDirtyFilesCommand() },
      { id: "file.saveAll", category: "File", title: "Save All", run: () => saveAllDirtyTabs() },
      { id: "file.closeTab", category: "File", title: "Close Current Tab", run: () => closeActiveTab() },
      { id: "file.closeAllTabs", category: "File", title: "Close All Tabs", run: () => closeAllTabs() },
      { id: "file.exportCsv", category: "File", title: "Export Live CSV\u2026", run: () => $("exportCsvBtn")?.click() },
      // Edit (single-file Find/Replace delegated to Monaco native inline widget; Find in Files uses floating dialog)
      {
        id: "edit.find",
        category: "Edit",
        title: "Find\u2026",
        shortcut: "Ctrl+F",
        run: () => {
          const ed = getMonacoEditor();
          if (ed) {
            ed.focus();
            ed.getAction("actions.find")?.run();
          }
        }
      },
      {
        id: "edit.replace",
        category: "Edit",
        title: "Replace\u2026",
        shortcut: "Ctrl+H",
        run: () => {
          const ed = getMonacoEditor();
          if (ed) {
            ed.focus();
            ed.getAction("editor.action.startFindReplaceAction")?.run();
          }
        }
      },
      { id: "edit.findInFiles", category: "Edit", title: "Find in Files\u2026", shortcut: "Ctrl+Alt+F", run: () => openFindInFilesDialog() },
      { id: "edit.findNext", category: "Edit", title: "Find Next", shortcut: "F3", run: () => getMonacoEditor()?.getAction("editor.action.nextMatchFindAction")?.run() },
      { id: "edit.findPrev", category: "Edit", title: "Find Previous", shortcut: "Shift+F3", run: () => getMonacoEditor()?.getAction("editor.action.previousMatchFindAction")?.run() },
      { id: "edit.gotoLine", category: "Edit", title: "Go to Line\u2026", shortcut: "Ctrl+G", run: () => promptGoToLine() },
      { id: "edit.gotoDef", category: "Edit", title: "Go to Definition / Header", shortcut: "F12", run: () => triggerGotoDefinition() },
      { id: "edit.gotoSymbol", category: "Edit", title: "Go to Symbol in File\u2026", shortcut: "@", run: () => openPalette("@") },
      { id: "edit.navBack", category: "Edit", title: "Navigate Back", shortcut: "Alt+\u2190", run: () => navHistory(-1) },
      { id: "edit.navFwd", category: "Edit", title: "Navigate Forward", shortcut: "Alt+\u2192", run: () => navHistory(1) },
      // View
      { id: "view.explorer", category: "View", title: "Project Explorer", run: () => sideSwitch("side-explorer") },
      { id: "view.symbols", category: "View", title: "Symbols (ELF/AXF)", run: () => sideSwitch("side-symbols") },
      { id: "view.svd", category: "View", title: "Peripheral Registers (SVD)", run: () => {
        sideSwitch("side-svd");
        loadSvdTree();
      } },
      { id: "view.git", category: "View", title: "Git Source Control", shortcut: "Ctrl+Shift+G", run: () => sideSwitch("side-git") },
      { id: "view.toggleSidebar", category: "View", title: "Toggle Primary Side Bar", shortcut: "Ctrl+B", run: () => toggleSidebar() },
      { id: "view.packs", category: "View", title: "CMSIS Packs / RTE", run: () => sideSwitch("side-packs") },
      { id: "view.output", category: "View", title: "Build Output", run: () => bottomSwitch("btab-output") },
      { id: "view.terminal", category: "View", title: "Terminal (PowerShell / CMD)", run: () => openTerminalTab() },
      {
        id: "view.callStack",
        category: "View",
        title: "Call Stack Window",
        run: () => {
          if (state.activeSession) activateTab("rtab-callstack");
          else logEvent("\u8BF7\u5148\u8FDB\u5165\u8C03\u8BD5\u6A21\u5F0F\u4EE5\u67E5\u770B Call Stack + Locals\u3002", "info");
        }
      },
      {
        id: "view.periodicUpdate",
        category: "View",
        title: "Periodic Window Update",
        run: () => {
          state.periodicWindowUpdate = !state.periodicWindowUpdate;
          try {
            localStorage.setItem("mcu-ide-periodic-update", String(state.periodicWindowUpdate));
          } catch {
          }
          const btn = $("menuPeriodicUpdateBtn");
          if (btn) btn.textContent = state.periodicWindowUpdate ? "\u2713 Periodic Window Update" : "Periodic Window Update";
          syncPeriodicDebugTimer();
          logEvent(`Periodic Window Update: ${state.periodicWindowUpdate ? "ON" : "OFF"}`, "info");
        }
      },
      { id: "view.trace", category: "View", title: "SWO/ITM Trace", run: () => bottomSwitch("btab-trace") },
      { id: "view.problems", category: "View", title: "Problems (\u95EE\u9898)", run: () => bottomSwitch("btab-problems") },
      { id: "view.togglePanel", category: "View", title: "Toggle Bottom Panel", shortcut: "Ctrl+J", run: () => toggleBottomPanel() },
      { id: "view.iconTheme", category: "Preferences", title: "File Icon Theme (\u6587\u4EF6\u56FE\u6807\u4E3B\u9898)\u2026", run: () => openIconThemeDialog() },
      { id: "view.toggleLocale", category: "Preferences", title: "Toggle Language (\u4E2D\u6587 / English)", run: () => toggleLocale() },
      { id: "view.localeZh", category: "Preferences", title: "Language: \u4E2D\u6587 (Chinese)", run: () => setLocale("zh") },
      { id: "view.localeEn", category: "Preferences", title: "Language: English (\u82F1\u6587)", run: () => setLocale("en") },
      { id: "view.toggleTheme", category: "View", title: "Toggle Dark / Light Theme", run: () => $("themeToggleBtn")?.click() },
      // Project
      { id: "project.options", category: "Project", title: "Options for Target\u2026", shortcut: "Alt+F7", run: () => openTargetOptions() },
      { id: "project.newGroup", category: "Project", title: "New Project Group\u2026", run: () => openAddGroupDialog() },
      { id: "project.addFile", category: "Project", title: "Add File to Group\u2026", run: () => openAddFileDialog(void 0, true) },
      { id: "project.cubemx", category: "Project", title: "STM32CubeMX \u914D\u7F6E\u8054\u52A8\u2026", run: () => openCubeMxDialog() },
      { id: "project.migrateCmake", category: "Project", title: "Migrate Keil \u2192 CMake\u2026", run: () => openMigrateWizard() },
      { id: "git.newBranch", category: "Git", title: "New Branch\u2026", run: () => openCreateBranchDialog() },
      { id: "packs.install", category: "Packs", title: "Install CMSIS Pack\u2026", run: () => openPackInstallDialog("") },
      {
        id: "project.driverSetup",
        category: "Project",
        title: "Target Driver Setup\u2026",
        run: () => openTargetOptions().then(() => {
          if (state.targetOptions) openDriverSetup("tds-tab-debug");
        })
      },
      { id: "project.build", category: "Project", title: "Build Target", shortcut: "F7", run: () => requestBuild(false, "build") },
      { id: "project.rebuild", category: "Project", title: "Rebuild All Target Files", run: () => requestBuild(false, "rebuild") },
      { id: "project.clean", category: "Project", title: "Clean Targets", run: () => requestBuild(false, "clean") },
      { id: "project.stopBuild", category: "Project", title: "Stop Build", run: () => cancelActiveBuild() },
      { id: "project.reindex", category: "Project", title: "Rebuild C/C++ Index", run: () => indexCppProject(true) },
      { id: "project.compileCommands", category: "Project", title: "Generate compile_commands.json", run: () => generateCompileCommands() },
      // Flash
      { id: "flash.download", category: "Flash", title: "Download (\u70E7\u5F55\u4E0B\u8F7D)", shortcut: "F8", run: () => executeFlashDownload() },
      { id: "flash.plan", category: "Flash", title: "Download Plan (Read-Only)\u2026", run: () => showFlashPlan() },
      { id: "flash.erase", category: "Flash", title: "Erase Flash (\u64E6\u9664\u82AF\u7247)\u2026", run: () => openFlashEraseDialog() },
      {
        id: "flash.configure",
        category: "Flash",
        title: "Configure Flash Tools\u2026",
        run: () => openTargetOptions().then(() => {
          if (state.targetOptions) openDriverSetup("tds-tab-flash");
        })
      },
      // Debug
      { id: "debug.toggle", category: "Debug", title: "Start / Stop Live Debug", shortcut: "Ctrl+F5", run: () => $("debugToggleBtn")?.click() },
      { id: "debug.halt", category: "Debug", title: "Halt Core (\u6682\u505C)", shortcut: "F6", run: () => runDebugAction("halt") },
      { id: "debug.reset", category: "Debug", title: "Reset CPU (\u91CD\u7F6E\u5E76\u505C\u6838)", shortcut: "Ctrl+Shift+F5", run: () => debugReset(true) },
      { id: "debug.resetAndRun", category: "Debug", title: "Reset & Run (\u91CD\u7F6E\u5E76\u8FD0\u884C)", run: () => debugReset(false) },
      { id: "debug.continue", category: "Debug", title: "Run / Continue (\u7EE7\u7EED)", shortcut: "F5", run: () => runDebugAction("continue") },
      { id: "debug.stepOver", category: "Debug", title: "Step Over (\u5355\u6B65\u8DF3\u8FC7)", shortcut: "F10", run: () => runDebugAction("step_over") },
      { id: "debug.stepIn", category: "Debug", title: "Step Into (\u5355\u6B65\u8DF3\u5165)", shortcut: "F11", run: () => runDebugAction("step_in") },
      { id: "debug.stepOut", category: "Debug", title: "Step Out (\u5355\u6B65\u8DF3\u51FA)", shortcut: "Shift+F11", run: () => runDebugAction("step_out") },
      { id: "debug.runToCursor", category: "Debug", title: "Run to Cursor Line (\u8FD0\u884C\u5230\u5149\u6807\u884C)", shortcut: "Ctrl+F10", run: () => runToCursorLine() },
      { id: "debug.step", category: "Debug", title: "Step Instruction (\u6C47\u7F16\u5355\u6B65)", run: () => runDebugAction("step") },
      {
        id: "debug.toggleBreakpoint",
        category: "Debug",
        title: "Toggle Breakpoint",
        shortcut: "F9",
        run: () => {
          const ed = getMonacoEditor();
          const pos = ed?.getPosition();
          if (state.activeTabPath && pos?.lineNumber) {
            toggleSourceBreakpoint(state.activeTabPath, pos.lineNumber);
          }
        }
      },
      {
        id: "debug.breakpoints",
        category: "Debug",
        title: "Breakpoints\u2026",
        shortcut: "Ctrl+Shift+B",
        run: () => openBreakpointsDialog()
      },
      { id: "debug.w1", category: "Debug", title: "Watch 1", run: () => {
        if (state.activeSession) activateTab("rtab-w1");
      } },
      { id: "debug.w2", category: "Debug", title: "Watch 2", run: () => {
        if (state.activeSession) activateTab("rtab-w2");
      } },
      { id: "debug.tune", category: "Debug", title: "Hot Tuning (\u8C03\u53C2)", run: () => {
        if (state.activeSession) activateTab("rtab-tune");
      } },
      { id: "debug.callstack", category: "Debug", title: "Call Stack & Locals", run: () => {
        if (state.activeSession) activateTab("rtab-callstack");
      } },
      { id: "debug.disasm", category: "Debug", title: "Disassembly Window (\u53CD\u6C47\u7F16)", run: () => bottomSwitch("btab-disasm") },
      { id: "debug.memory", category: "Debug", title: "Memory Window (\u5185\u5B58)", run: () => bottomSwitch("btab-memory") },
      // Peripherals
      { id: "periph.svd", category: "Peripherals", title: "System Viewer (CMSIS-SVD)", run: () => {
        sideSwitch("side-svd");
        loadSvdTree();
      } },
      { id: "periph.refresh", category: "Peripherals", title: "Refresh SVD Registers", run: () => loadSvdTree() },
      // Tools
      { id: "tools.termPs", category: "Tools", title: "New PowerShell Terminal", run: () => openTerminalTab().then(() => createTerminal("powershell", false)) },
      { id: "tools.termCmd", category: "Tools", title: "New CMD Terminal", run: () => openTerminalTab().then(() => createTerminal("cmd", false)) },
      { id: "tools.termSplit", category: "Tools", title: "Split Active Terminal", shortcut: "Ctrl+Shift+5", run: () => openTerminalTab().then(() => splitActiveTerminal()) },
      { id: "tools.quickOpen", category: "Tools", title: "Quick Open File / Symbol\u2026", shortcut: "Ctrl+P", run: () => openPalette("") },
      { id: "tools.palette", category: "Tools", title: "Command Palette\u2026", shortcut: "Ctrl+Shift+P", run: () => openPalette(">") },
      { id: "tools.auth", category: "Tools", title: "MCP Authorization Queue", run: () => {
        bottomSwitch("btab-auth");
        refreshGrants();
      } },
      { id: "tools.refreshProbes", category: "Tools", title: "Refresh USB Probes", run: () => refreshProbeDropdowns() },
      // Window
      {
        id: "win.reset",
        category: "Window",
        title: "Reset Panel Layout",
        run: () => {
          document.body.style.removeProperty("--sidebar-size");
          document.body.style.removeProperty("--panel-size");
          document.body.style.removeProperty("--watch-size");
          setBottomPanelOpen(true);
          activateTab("btab-output");
          sideSwitch("side-explorer");
        }
      },
      { id: "win.closeAll", category: "Window", title: "Close All Editor Tabs", run: () => closeAllTabs() },
      { id: "win.focusEditor", category: "Window", title: "Focus Editor", run: () => getMonacoEditor()?.focus() },
      { id: "win.focusTerminal", category: "Window", title: "Focus Terminal", run: () => openTerminalTab().then(focusActiveTerminalInput) },
      // Help
      {
        id: "help.doctor",
        category: "Help",
        title: "Doctor / Environment Info",
        run: () => {
          openOutputPanel();
          api("/api/doctor").then(({ json }) => {
            setOutputText(`[${tsNow()}] *** Rust MCU Studio Environment (Doctor) ***
${JSON.stringify(json, null, 2)}`);
          });
        }
      },
      {
        id: "help.shortcuts",
        category: "Help",
        title: "Keyboard Shortcuts",
        run: () => {
          openOutputPanel();
          const lines = ["Rust MCU Studio \u5FEB\u6377\u952E (\u7531 CommandRegistry \u52A8\u6001\u751F\u6210):"];
          for (const c of commandRegistry.listCommands()) {
            if (c.shortcut) {
              lines.push(`  ${c.shortcut.padEnd(16)} ${c.category}: ${c.title} (${c.id})`);
            }
          }
          setOutputText(lines.join("\n"));
        }
      },
      {
        id: "help.checkUpdate",
        category: "Help",
        title: "Check for Updates",
        run: async () => {
          const { json } = await api("/api/app/update/check");
          if (!json.ok) {
            window.alert(`\u68C0\u67E5\u66F4\u65B0\u5931\u8D25\uFF1A${json.error?.message || "\u672A\u77E5\u9519\u8BEF"}`);
            return;
          }
          const info = json.data;
          if (!info?.supported) {
            window.alert("\u5F53\u524D\u8FD0\u884C\u6A21\u5F0F\u4E0D\u652F\u6301\u5E94\u7528\u5185\u81EA\u52A8\u66F4\u65B0\uFF08\u8BF7\u4F7F\u7528\u684C\u9762\u7248\u5B89\u88C5\u5305\uFF09\u3002");
            return;
          }
          if (!info.available) {
            window.alert(`\u5F53\u524D\u5DF2\u662F\u6700\u65B0\u7248\u672C (${info.currentVersion})\u3002`);
            return;
          }
          const dirtyHint = state.openTabs.some((t2) => t2.dirty) ? "\n\n\u6CE8\u610F\uFF1A\u5F53\u524D\u6709\u672A\u4FDD\u5B58\u6587\u4EF6\uFF0C\u66F4\u65B0\u540E\u5C06\u91CD\u542F\u5E94\u7528\u3002" : "";
          const notes = info.notes ? `

\u66F4\u65B0\u8BF4\u660E\uFF1A
${info.notes}` : "";
          if (!window.confirm(`\u53D1\u73B0\u65B0\u7248\u672C ${info.version}\uFF08\u5F53\u524D ${info.currentVersion}\uFF09\u3002${notes}${dirtyHint}

\u662F\u5426\u7ACB\u5373\u4E0B\u8F7D\u5E76\u5B89\u88C5\u66F4\u65B0\uFF1F`)) {
            return;
          }
          openOutputPanel();
          setOutputText(`[${tsNow()}] *** Downloading update ${info.version} ***
\u8BF7\u7A0D\u5019\uFF0C\u4E0B\u8F7D\u6821\u9A8C\u5B8C\u6210\u540E\u5C06\u81EA\u52A8\u5B89\u88C5\u5E76\u91CD\u542F...`);
          const { json: inst } = await api("/api/app/update/install", { method: "POST" });
          if (!inst.ok) {
            setOutputText(`[${tsNow()}] *** Update failed ***
${inst.error?.message || "\u672A\u77E5\u9519\u8BEF"}`);
            window.alert(`\u66F4\u65B0\u5931\u8D25\uFF1A${inst.error?.message || "\u672A\u77E5\u9519\u8BEF"}`);
          }
        }
      },
      {
        id: "help.about",
        category: "Help",
        title: "About Rust MCU Studio",
        run: () => window.alert("Rust MCU Studio\nWindows-first \u5D4C\u5165\u5F0F IDE \xB7 Monaco Editor \xB7 clangd LSP \xB7 ConPTY \u7EC8\u7AEF \xB7 \u65E0\u505C\u6838 Live Watch")
      }
    ];
    for (const c of cmds) commandRegistry.registerCommand(c);
    const notInMonaco = (e) => !Boolean(e.target?.closest?.(".monaco-editor"));
    commandRegistry.registerKeybinding({ key: "f", code: "KeyF", ctrl: true, alt: true, command: "edit.findInFiles" });
    commandRegistry.registerKeybinding({ key: "f", code: "KeyF", ctrl: true, command: "edit.find", when: notInMonaco });
    commandRegistry.registerKeybinding({ key: "h", code: "KeyH", ctrl: true, command: "edit.replace", when: notInMonaco });
    commandRegistry.registerKeybinding({ key: "F3", command: "edit.findNext" });
    commandRegistry.registerKeybinding({ key: "F3", shift: true, command: "edit.findPrev" });
    commandRegistry.registerKeybinding({ key: "n", code: "KeyN", ctrl: true, command: "file.new" });
    commandRegistry.registerKeybinding({ key: "o", code: "KeyO", ctrl: true, command: "file.openFile" });
    commandRegistry.registerKeybinding({ key: "s", code: "KeyS", ctrl: true, command: "file.save" });
    commandRegistry.registerKeybinding({ key: "j", code: "KeyJ", ctrl: true, command: "view.togglePanel" });
    commandRegistry.registerKeybinding({ key: "b", code: "KeyB", ctrl: true, command: "view.toggleSidebar" });
    commandRegistry.registerKeybinding({ key: "e", code: "KeyE", ctrl: true, shift: true, command: "view.explorer" });
    commandRegistry.registerKeybinding({ key: "g", code: "KeyG", ctrl: true, shift: true, command: "view.git" });
    commandRegistry.registerKeybinding({ key: "m", code: "KeyM", ctrl: true, shift: true, command: "view.problems" });
    commandRegistry.registerKeybinding({ key: "`", code: "Backquote", ctrl: true, command: "view.terminal" });
    commandRegistry.registerKeybinding({ key: "p", code: "KeyP", ctrl: true, command: "tools.quickOpen" });
    commandRegistry.registerKeybinding({ key: "p", code: "KeyP", ctrl: true, shift: true, command: "tools.palette" });
    commandRegistry.registerKeybinding({ key: "g", code: "KeyG", ctrl: true, command: "edit.gotoLine" });
    commandRegistry.registerKeybinding({ key: "F12", command: "edit.gotoDef", when: notInMonaco });
    commandRegistry.registerKeybinding({ key: "BrowserBack", command: "edit.navBack" });
    commandRegistry.registerKeybinding({ key: "ArrowLeft", alt: true, command: "edit.navBack" });
    commandRegistry.registerKeybinding({ key: "-", ctrl: true, command: "edit.navBack" });
    commandRegistry.registerKeybinding({ key: "BrowserForward", command: "edit.navFwd" });
    commandRegistry.registerKeybinding({ key: "ArrowRight", alt: true, command: "edit.navFwd" });
    commandRegistry.registerKeybinding({ key: "_", ctrl: true, shift: true, command: "edit.navFwd" });
    commandRegistry.registerKeybinding({ key: "-", ctrl: true, shift: true, command: "edit.navFwd" });
    commandRegistry.registerKeybinding({ key: "F7", alt: true, command: "project.options" });
    commandRegistry.registerKeybinding({ key: "F5", ctrl: true, command: "debug.toggle" });
    commandRegistry.registerKeybinding({ key: "F5", ctrl: true, shift: true, command: "debug.reset", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F5", command: "debug.continue", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F6", command: "debug.halt", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F9", command: "debug.toggleBreakpoint" });
    commandRegistry.registerKeybinding({ key: "b", code: "KeyB", ctrl: true, shift: true, command: "debug.breakpoints" });
    commandRegistry.registerKeybinding({ key: "F10", command: "debug.stepOver", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F10", ctrl: true, command: "debug.runToCursor", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F11", command: "debug.stepIn", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F11", shift: true, command: "debug.stepOut", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F11", ctrl: true, command: "debug.stepOut", when: () => Boolean(state.activeSession) });
    commandRegistry.registerKeybinding({ key: "F7", command: "project.build" });
    commandRegistry.registerKeybinding({ key: "F8", command: "flash.download" });
    commandRegistry.registerKeybinding({ key: "5", code: "Digit5", ctrl: true, shift: true, command: "tools.termSplit" });
  }

  // src/commands/menubar.ts
  function initMenubar() {
    const bar = $("ideMenubar");
    if (!bar) return;
    const triggers = Array.from(bar.querySelectorAll(".menubar-trigger"));
    const menuFor = (btn) => document.getElementById(btn.getAttribute("commandfor") || "");
    const hasInvokers = "commandForElement" in HTMLButtonElement.prototype;
    triggers.forEach((btn, idx) => {
      const pop = menuFor(btn);
      if (!pop) return;
      if (!hasInvokers) {
        btn.addEventListener("click", () => {
          const open = pop.matches(":popover-open");
          closeAllMenus();
          if (!open) pop.showPopover({ source: btn });
        });
      }
      pop.addEventListener("toggle", (e) => {
        const isOpen = e.newState === "open";
        btn.setAttribute("aria-expanded", isOpen ? "true" : "false");
        if (isOpen) positionMenuFallback(pop, btn);
      });
      btn.addEventListener("pointerenter", () => {
        const anyOpen = triggers.some((t2) => menuFor(t2)?.matches(":popover-open"));
        if (anyOpen && !pop.matches(":popover-open")) {
          closeAllMenus();
          try {
            pop.showPopover({ source: btn });
          } catch {
          }
        }
      });
      btn.addEventListener("keydown", (e) => {
        if (e.key === "ArrowRight") {
          e.preventDefault();
          const nxt = triggers[(idx + 1) % triggers.length];
          closeAllMenus();
          nxt.focus();
          try {
            menuFor(nxt)?.showPopover({ source: nxt });
          } catch {
          }
        } else if (e.key === "ArrowLeft") {
          e.preventDefault();
          const prv = triggers[(idx - 1 + triggers.length) % triggers.length];
          closeAllMenus();
          prv.focus();
          try {
            menuFor(prv)?.showPopover({ source: prv });
          } catch {
          }
        } else if (e.key === "ArrowDown") {
          e.preventDefault();
          if (!pop.matches(":popover-open")) {
            try {
              pop.showPopover({ source: btn });
            } catch {
            }
          }
          pop.querySelector("button")?.focus();
        }
      });
    });
    if (!("focusGroup" in HTMLElement.prototype)) {
      document.querySelectorAll('[focusgroup~="menu"]').forEach((group) => {
        group.setAttribute("role", "menu");
        group.querySelectorAll("button:not([role])").forEach((item) => item.setAttribute("role", "menuitem"));
        group.addEventListener("keydown", (event) => {
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
          const items2 = [...group.querySelectorAll("button")].filter((x) => !x.disabled);
          const cur = items2.indexOf(document.activeElement);
          if (cur < 0) return;
          const next = event.key === "Home" ? 0 : event.key === "End" ? items2.length - 1 : (cur + (event.key === "ArrowUp" ? -1 : 1) + items2.length) % items2.length;
          event.preventDefault();
          items2[next].focus({ preventScroll: true });
        });
      });
    }
    bar.querySelectorAll("[data-cmd]").forEach((item) => {
      item.addEventListener("click", () => {
        const cmd = item.dataset.cmd;
        closeAllMenus();
        if (cmd) commandRegistry.execute(cmd);
      });
    });
    bar.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        const openBtn = triggers.find((t2) => menuFor(t2)?.matches(":popover-open"));
        if (openBtn) {
          closeAllMenus();
          openBtn.focus();
        }
      }
    });
  }

  // src/main.ts
  function initEvents() {
    document.querySelectorAll(".topbar [data-cmd]").forEach((button) => {
      button.addEventListener("click", () => commandRegistry.execute(button.dataset.cmd));
    });
    $("targetSelect").addEventListener("change", async (e) => {
      await switchActiveTarget(e.target.value);
    });
    $("buildBtn").addEventListener("click", () => requestBuild(false, "build"));
    $("rebuildBtn").addEventListener("click", () => requestBuild(false, "rebuild"));
    $("cleanBtn").addEventListener("click", () => requestBuild(false, "clean"));
    $("cancelBuildBtn").addEventListener("click", cancelActiveBuild);
    $("flashPlanBtn").addEventListener("click", showFlashPlan);
    $("flashDownloadBtn")?.addEventListener("click", executeFlashDownload);
    $("packsBtn").addEventListener("click", () => {
      document.querySelector('[data-side="side-packs"]')?.click();
      loadPacks();
    });
    $("targetOptionsBtn").addEventListener("click", () => openTargetOptions());
    $("paletteBtn").addEventListener("click", () => openPalette(""));
    syncDebugModeUi();
    $("debugModeMenu")?.querySelectorAll("[data-debug-mode]")?.forEach((btn) => {
      btn.addEventListener("click", () => {
        const mode = btn.dataset.debugMode === "halt" ? "halt" : "live";
        state.debugStartMode = mode;
        state.runConfig.debug_mode = mode;
        saveRunConfig();
        syncDebugModeUi();
        try {
          $("debugModeMenu")?.hidePopover?.();
        } catch {
        }
        logEvent(`\u5DF2\u5207\u6362\u8C03\u8BD5\u6A21\u5F0F\uFF1A${mode === "halt" ? "\u505C\u673A\u8C03\u8BD5 (Halted)" : "\u4E0D\u505C\u673A\u8C03\u8BD5 (Live / Halt=0)"}`);
      });
    });
    $("debugToggleBtn").addEventListener("click", async () => {
      if (state.activeSession) {
        openOutputPanel();
        appendOutputLine(`[${tsNow()}] *** Stopping Live Debug session ***`);
        $("debugToggleBtn").disabled = true;
        try {
          const { json } = await api("/api/live/close", {
            method: "POST",
            body: JSON.stringify({ session_id: state.activeSession?.session_id })
          });
          if (!json.ok) {
            const code = json.error?.code || "";
            if (code === "ProbeDisconnected" || code === "SessionStale" || code === "NotFound") {
              appendOutputLine(`\u4F1A\u8BDD\u5DF2\u5931\u6548 (${code})\uFF0C\u6B63\u5728\u9000\u51FA\u8C03\u8BD5\u89C6\u56FE\u3002`);
            } else {
              throw new Error(json.error?.message || "\u672A\u786E\u8BA4\u65AD\u5F00");
            }
          }
        } catch (error) {
          const msg = String(error);
          if (msg.includes("Failed to fetch") || msg.includes("NetworkError")) {
            appendOutputLine(`\u540E\u7AEF\u8FDE\u63A5\u5DF2\u4E2D\u65AD\uFF0C\u5F3A\u5236\u9000\u51FA\u8C03\u8BD5\u89C6\u56FE\uFF1A${error}`);
          } else {
            appendOutputLine(`\u9000\u51FA\u8C03\u8BD5\u5931\u8D25\uFF0C\u4FDD\u7559\u5F53\u524D\u4F1A\u8BDD\u89C6\u56FE\uFF1A${error}`);
            return;
          }
        } finally {
          $("debugToggleBtn").disabled = false;
        }
        appendOutputLine(`[${tsNow()}] *** Live Debug stopped. Live Watch hidden. ***`);
        logEvent("Debug session stopped. Live Watch hidden.");
        setDebugMode(false, null);
      } else {
        await startDebugSession();
      }
    });
    $("panelToggleBtn").addEventListener("click", toggleBottomPanel);
    $("langToggleBtn")?.addEventListener("click", toggleLocale);
    $("maximizePanelBtn").addEventListener("click", () => {
      const expanded = document.body.classList.toggle("panel-expanded");
      $("maximizePanelBtn").setAttribute("aria-pressed", String(expanded));
      $("maximizePanelBtn").textContent = expanded ? "\u2304" : "\u2303";
    });
    $("closeBottomBtn").addEventListener("click", () => setBottomPanelOpen(false));
    $("clearOutputBtn").addEventListener("click", () => setOutputText(""));
    $("statusPanelBtn").addEventListener("click", toggleBottomPanel);
    $("statusProblemsBtn").addEventListener("click", () => {
      setBottomPanelOpen(true);
      activateTab("btab-problems");
    });
    $("cursorStatus").addEventListener("click", promptGoToLine);
    $("editorDiagClose").addEventListener("click", () => {
      $("editorDiagBanner").hidden = true;
    });
    $("navBackBtn").addEventListener("click", () => navHistory(-1));
    $("navFwdBtn").addEventListener("click", () => navHistory(1));
    $("findBtn").addEventListener("click", () => openFindInFilesDialog());
    initFindEvents();
    initTargetOptionsEvents();
    initFileOptionsEvents();
    initFolderSetupEvents();
    initDriverSetupEvents();
    initFlashEraseEvents();
    initFlashDownloadEvents();
    initTreeEvents();
    initGitEvents();
    initPacksEvents();
    initCubeMxEvents();
    initMigrateEvents();
    initTraceEvents();
    initDebugEvents();
    $("buildDialog").addEventListener("close", () => {
      const val = $("buildDialog").returnValue;
      $("buildDialog").returnValue = "";
      const mode = consumePendingTrustBuildMode();
      if (val === "confirm") {
        const path = state.project?.project_path;
        if (path && $("rememberTrustChk").checked) state.trustedProjects.add(path);
        requestBuild(true, mode);
      } else {
        appendOutputLine(`[${tsNow()}] *** ${mode.toUpperCase()} cancelled by user ***`);
        $("buildOutputStatus").textContent = "Cancelled";
      }
    });
    $("paletteInput").addEventListener("input", renderPaletteItems);
    $("paletteInput").addEventListener("keydown", (e) => {
      if (e.isComposing) return;
      if (e.key === "ArrowDown") {
        e.preventDefault();
        highlightPaletteIndex(state.paletteIndex + 1);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        highlightPaletteIndex(state.paletteIndex - 1);
      } else if (e.key === "Enter") {
        e.preventDefault();
        const item = state.paletteItems[state.paletteIndex];
        if (item) {
          $("paletteDialog").close();
          item.run();
        }
      }
    });
    $("refreshSvdBtn").addEventListener("click", () => loadSvdTree());
    $("svdPeriphSelect").addEventListener("change", (e) => loadSvdTree(e.target.value));
    $("svdFilterInput").addEventListener("input", renderSvdRegisters);
    $("refreshGitBtn").addEventListener("click", loadGitStatus);
    $("refreshGrantsBtn").addEventListener("click", refreshGrants);
    $("btab-auth")?.addEventListener("click", () => void refreshGrants());
    $("lspStatus")?.addEventListener("click", async () => {
      if (state.project?.project_path && lspClient.available && !lspClient.ready) {
        await lspClient.connect(state.project.project_path, state.activeTarget?.name);
        return;
      }
      const { json } = await api("/api/lang/lsp/status");
      openOutputPanel();
      if (json.ok && json.data?.available) {
        setOutputText(`[${tsNow()}] *** C/C++ LSP Engine: clangd ***
Path: ${json.data.path}
Connected: ${lspClient.ready}`);
      } else {
        setOutputText(`[${tsNow()}] *** C/C++ LSP Engine: Built-in cpp_index fallback ***
\u672A\u68C0\u6D4B\u5230\u672C\u673A clangd\u3002
\u5B89\u88C5 LLVM clangd \u540E\u53EF\u81EA\u52A8\u5347\u7EA7\u4E3A\u8BED\u4E49\u7EA7\u8865\u5168/\u60AC\u505C/\u8DF3\u8F6C/\u91CD\u6784\uFF1A
  winget install LLVM.LLVM`);
      }
    });
    for (const evName of ["mousedown", "mouseup", "auxclick"]) {
      window.addEventListener(evName, (e) => {
        if (e.button === 3 || e.button === 4) {
          e.preventDefault();
          e.stopPropagation();
          if (evName === "mouseup") navHistory(e.button === 3 ? -1 : 1);
        }
      }, true);
    }
    try {
      window.history.pushState({ mcuGuard: true }, "");
      window.addEventListener("popstate", () => {
        if (state.navBack.length) navHistory(-1);
        window.history.pushState({ mcuGuard: true }, "");
      });
    } catch {
    }
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && isFindDialogOpen()) {
        e.preventDefault();
        e.stopPropagation();
        hideFindDialog();
        return;
      }
      commandRegistry.dispatchKeyEvent(e);
    }, true);
    window.addEventListener("beforeunload", (e) => {
      if (state.openTabs.some((t2) => t2.dirty) || state.isBuilding || Boolean(state.activeSession)) {
        e.preventDefault();
        e.returnValue = "";
      }
    });
    window.addEventListener("focus", () => {
      void checkExternalChanges();
    });
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") {
        void checkExternalChanges();
      }
    });
    window.setInterval(() => {
      if (document.visibilityState === "visible") {
        void checkExternalChanges();
      }
    }, 3e3);
  }
  window.mcuStudio = {
    commands: commandRegistry,
    state,
    api,
    icons: getIconApi(),
    i18n: { getLocale, setLocale, toggleLocale, t }
  };
  registerIconRefreshCallback(() => {
    renderProjectTree();
    renderEditorTabs();
    syncEditorView(null);
    const gitPane = document.getElementById("side-git");
    if (gitPane && !gitPane.hidden) loadGitStatus();
  });
  registerAllCommands();
  initActivityBar();
  initTabs();
  initTheme();
  initI18n();
  initFileIcons();
  initMonacoEditor();
  initBreakpointsDialog();
  renderBreakpointsList();
  lspClient.updateStatusBadge();
  initDialogClosedByFallback();
  initMenubar();
  initTerminal();
  initScope();
  initEvents();
  loadDoctor();
  refreshLiveStatus();
  refreshGrants();
  loadWorkspaceMemory().then((ws) => {
    if (ws.lastProject && !state.project) {
      void inspectProject(ws.lastProject);
    }
  });
})();
