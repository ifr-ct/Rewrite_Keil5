export interface OpenTab {
  path: string;
  name: string;
  kind?: "file" | "scope";
  content: string;
  originalContent: string;
  eol: "\r\n" | "\n";
  mtimeMs: number | null;
  dirty: boolean;
  model?: any;
  viewState?: any;
  changeDisposable?: any;
  lspVersion?: number;
  externalConflict?: {
    diskContent: string;
    diskEol: "\r\n" | "\n";
    diskMtimeMs: number | null;
  } | null;
  externalDeleted?: boolean;
  diffMode?: boolean;
}

export interface WatchVar {
  name: string;
  path?: string;
  address: number | null;
  scalar_type: string;
  type_name?: string | null;
  type_id?: number | null;
  has_children?: boolean;
  is_pointer?: boolean;
  is_bitfield?: boolean;
  is_function_pointer?: boolean;
  enum_values?: Array<[number, string]>;
  expanded?: boolean;
  loading?: boolean;
  children?: WatchVar[];
  error_text?: string | null;
  poll_key?: string | null;
  color: string;
  latestVal?: number | null;
  rawBits?: number | null;
  rawHex?: string | null;
  quality?: string | null;
}

export interface BuildDiagnostic {
  severity: string;
  file?: string | null;
  line?: number | null;
  column?: number | null;
  message: string;
}

export interface ApiResult<T = any> {
  status: number;
  json: {
    ok: boolean;
    data?: T;
    error?: { code?: string; message?: string; path?: string; [k: string]: any };
    [k: string]: any;
  };
}

export interface CommandSpec {
  id: string;
  title: string;
  category: string;
  shortcut?: string;
  run: (...args: any[]) => any;
}

export interface KeybindingSpec {
  key: string;
  code?: string;
  ctrl?: boolean;
  shift?: boolean;
  alt?: boolean;
  command: string;
  when?: (e: KeyboardEvent) => boolean;
}

export interface MenuContribution {
  menuId: string;
  id: string;
  label: string;
  shortcut?: string;
  run?: () => any;
}

export interface ToolbarContribution {
  id: string;
  label: string;
  title?: string;
  command: string;
}

export interface PanelContribution {
  id: string;
  title: string;
  onShow?: (body: HTMLElement) => void;
}

export interface TerminalPane {
  termId: string;
  title: string;
  shell: string;
  cols: number;
  rows: number;
  exited: boolean;
  exitCode: number | null;
  term: any;
  fitAddon: any;
  ws: WebSocket | null;
  resizeObserver: ResizeObserver | null;
  hostEl: HTMLElement | null;
  connected: boolean;
  disposed: boolean;
  pollTimer?: number | null;
  offset?: number;
}

export interface TerminalGroup {
  id: string;
  paneIds: string[];
}

export type DebugStartMode = "live" | "halt";

export interface StudioRunConfig {
  probe_serial: string;
  chip: string;
  elf_path: string;
  whitelist_path: string;
  debug_mode: DebugStartMode;
  reset_on_connect: boolean;
  flash_backend: "probe_rs" | "uv4";
  flash_clock_khz: number;
  flash_erase_mode: string;
  flash_preverify: boolean;
  flash_verify: boolean;
  flash_reset_and_run: boolean;
  flash_flm: string;
  flash_dbgconf: string;
  flash_dbgconf_stop: boolean;
}

export interface StudioState {
  project: any;
  activeTarget: any;
  targetOptions: any;
  elfPath: string;
  compiledBuildId: string | null;
  compiledElfPath: string;
  activeSession: any;
  whitelist: { rules: any[] };
  openTabs: OpenTab[];
  activeTabPath: string | null;
  watch1: WatchVar[];
  watch2: WatchVar[];
  symbolsCache: any[];
  hexDisplay: boolean;
  samples: Array<{ t: number; values: Record<string, number> }>;
  polling: boolean;
  pollTimer: number | null;
  batches: number;
  busReads: number;
  receipts: any[];
  pendingTune: any;
  symDebounce: number | null;
  diagErrors: number;
  diagWarnings: number;
  trustedProjects: Set<string>;
  buildJobTimer: number | null;
  buildTickTimer: number | null;
  buildStartMs: number;
  isBuilding: boolean;
  lastBuildLog: string;
  svdPath: string;
  svdRegisters: any[];
  svdValues: Record<string, any>;
  paletteItems: any[];
  paletteIndex: number;
  navBack: Array<{ path: string; line: number }>;
  navForward: Array<{ path: string; line: number }>;
  langIndexed: boolean;
  findHistory: string[];
  lastFindMatches: any[];
  lastFindCursor: number;
  lastDiagnostics: BuildDiagnostic[];
  sourceBreakpoints: Map<string, Set<number>>;
  breakpointConfigs: SavedBreakpointConfig[];
  haltedPcLocation: { path: string; line: number } | null;
  lastDebugSnapshot: any;
  selectedFrameIndex: number;
  expandedFrames: Set<number>;
  editingWatch: { idx: number; name: string; initialText: string } | null;
  periodicWindowUpdate: boolean;
  periodicDebugTimer: number | null;
  prevRegisters: Record<string, number> | null;
  prevMemoryDump: { address: number; bytes: number[] } | null;
  boundBreakpoints: BoundBreakpointInfo[];
  debugStartMode: DebugStartMode;
  runConfig: StudioRunConfig;
  availableProbes: Array<{ serial: string; identifier: string }>;
}

export interface BoundBreakpointInfo {
  id?: number;
  kind?: "execution" | "watchpoint";
  address: number;
  file?: string | null;
  line?: number | null;
  requested_line?: number | null;
  symbol?: string | null;
  enabled?: boolean;
  condition?: string | null;
  hit_count_target?: number;
  hit_count?: number;
  total_hits?: number;
  command?: string | null;
  access?: "read" | "write" | "read_write" | null;
  size?: number | null;
  expression?: string | null;
  last_error?: string | null;
  hw_match_value?: number | null;
  watchpoint_mode?: "hw_value" | "hw_trap" | "sw_poll" | null;
}

export interface SavedBreakpointConfig {
  key: string;
  kind: "execution" | "watchpoint";
  expression: string;
  file?: string | null;
  line?: number | null;
  address?: number | null;
  condition?: string | null;
  hit_count_target?: number;
  command?: string | null;
  access?: "read" | "write" | "read_write" | null;
  size?: number | null;
  size_unit?: "bytes" | "objects";
  enabled: boolean;
}

declare global {
  interface Window {
    monaco?: any;
    uPlot?: any;
    AxonScopeManager?: any;
    Terminal?: any;
    FitAddon?: { FitAddon: any };
    __mcuOnAddWatchChannel?: (channel: 1 | 2 | "both") => void;
    __mcuOnAddToScope?: () => void;
    __mcuOnScopeTabShown?: () => void;
    __mcuOnScopeTabHidden?: () => void;
    __mcuOnScopeTabClosed?: () => void;
    __mcuOnScopeThemeChange?: () => void;
    __mcuOnBreakpointChanged?: () => void;
    __mcuOnBreakpointsUpdated?: () => void;
    mcuStudio?: {
      commands: any;
      state: StudioState;
      api: (url: string, opts?: RequestInit) => Promise<ApiResult>;
      icons?: any;
      i18n?: any;
    };
  }
}
