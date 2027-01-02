export type Locale = "zh" | "en";

const STORAGE_KEY = "mcu-ide-locale";

/**
 * Exact-phrase translation pairs [sourceText, zh, en].
 * Source text matches the initial HTML/JS literal so toggling zh <-> en
 * produces pure Chinese or pure English (no mixed parenthetical labels).
 */
const PAIRS: Array<[string, string, string]> = [
  // Top Menubar Triggers
  ["File", "文件", "File"],
  ["Edit", "编辑", "Edit"],
  ["View", "视图", "View"],
  ["Project", "工程", "Project"],
  ["Flash", "烧录", "Flash"],
  ["Debug", "调试", "Debug"],
  ["Peripherals", "外设", "Peripherals"],
  ["Tools", "工具", "Tools"],
  ["Git", "Git", "Git"],
  ["Window", "窗口", "Window"],
  ["Help", "帮助", "Help"],

  // File Menu
  ["New File…", "新建文件…", "New File…"],
  ["Open Project…", "打开工程…", "Open Project…"],
  ["Open File…", "打开文件…", "Open File…"],
  ["Save", "保存", "Save"],
  ["Save All", "全部保存", "Save All"],
  ["Close Current Tab", "关闭当前标签页", "Close Current Tab"],
  ["Close All Tabs", "关闭所有标签页", "Close All Tabs"],
  ["Export Live CSV…", "导出实时 CSV…", "Export Live CSV…"],

  // Edit Menu
  ["Find…", "查找…", "Find…"],
  ["Replace…", "替换…", "Replace…"],
  ["Find in Files…", "在文件中查找…", "Find in Files…"],
  ["Go to Line…", "跳转到行…", "Go to Line…"],
  ["Go to Definition", "跳转到定义", "Go to Definition"],
  ["Go to Definition / Header", "跳转到定义 / 头文件", "Go to Definition / Header"],
  ["Go to Symbol in File…", "跳转到文件符号…", "Go to Symbol in File…"],
  ["Navigate Back", "后退", "Navigate Back"],
  ["Navigate Forward", "前进", "Navigate Forward"],

  // View Menu
  ["Project Explorer", "工程资源管理器", "Project Explorer"],
  ["Toggle Side Bar", "切换侧边栏", "Toggle Side Bar"],
  ["Toggle Primary Side Bar", "切换主侧边栏", "Toggle Primary Side Bar"],
  ["Symbols (ELF/AXF)", "符号浏览器 (ELF/AXF)", "Symbols (ELF/AXF)"],
  ["Peripheral Registers (SVD)", "外设寄存器 (SVD)", "Peripheral Registers (SVD)"],
  ["Git Source Control", "Git 源代码管理", "Git Source Control"],
  ["CMSIS Packs / RTE", "CMSIS 软件包 / RTE", "CMSIS Packs / RTE"],
  ["Build Output", "构建输出", "Build Output"],
  ["Terminal (PowerShell / CMD)", "终端 (PowerShell / CMD)", "Terminal (PowerShell / CMD)"],
  ["Call Stack Window", "调用栈窗口", "Call Stack Window"],
  ["SWO/ITM Trace", "SWO/ITM 跟踪", "SWO/ITM Trace"],
  ["Problems (问题)", "问题", "Problems"],
  ["Periodic Window Update", "周期刷新调试窗口", "Periodic Window Update"],
  ["✓ Periodic Window Update", "✓ 周期刷新调试窗口", "✓ Periodic Window Update"],
  ["Toggle Bottom Panel", "切换底部面板", "Toggle Bottom Panel"],
  ["File Icon Theme (文件图标主题)…", "文件图标主题…", "File Icon Theme…"],
  ["Toggle Dark / Light Theme", "切换明暗主题", "Toggle Dark / Light Theme"],
  ["Switch Language (中 / EN)", "切换语言：英文 (EN)", "Switch Language: Chinese (中)"],

  // Project Menu
  ["Options for Target…", "目标选项…", "Options for Target…"],
  ["Target Driver Setup…", "调试驱动设置…", "Target Driver Setup…"],
  ["New Project Group…", "新建工程组…", "New Project Group…"],
  ["Add File to Group…", "添加文件到组…", "Add File to Group…"],
  ["Migrate Keil → CMake…", "Keil 迁移至 CMake…", "Migrate Keil → CMake…"],
  ["Build Target", "构建目标", "Build Target"],
  ["Rebuild All Target Files", "重新构建全部", "Rebuild All Target Files"],
  ["Clean Targets", "清理目标产物", "Clean Targets"],
  ["Stop Build", "终止构建", "Stop Build"],
  ["Rebuild C/C++ Index", "重建 C/C++ 索引", "Rebuild C/C++ Index"],
  ["Generate compile_commands.json", "生成 compile_commands.json", "Generate compile_commands.json"],

  // Flash Menu
  ["Download (烧录下载)…", "下载烧录…", "Download…"],
  ["Download Plan (Read-Only)…", "下载计划（只读）…", "Download Plan (Read-Only)…"],
  ["Erase Flash (擦除芯片)…", "擦除 Flash…", "Erase Flash…"],
  ["Configure Flash Tools…", "配置烧录工具…", "Configure Flash Tools…"],

  // Debug Menu
  ["Start / Stop Live Debug", "开始 / 停止调试", "Start / Stop Live Debug"],
  ["Halt Core (暂停)", "暂停核心", "Halt Core"],
  ["Reset CPU (重置并停核)", "复位并停核", "Reset CPU (Halt)"],
  ["Reset & Run (重置并运行)", "复位并运行", "Reset & Run"],
  ["Run / Continue (继续)", "运行 / 继续", "Run / Continue"],
  ["Step Over (单步跳过)", "单步跳过", "Step Over"],
  ["Step Into (单步跳入)", "单步跳入", "Step Into"],
  ["Step Out (单步跳出)", "单步跳出", "Step Out"],
  ["Run to Cursor Line (运行到光标行)", "运行到光标行", "Run to Cursor Line"],
  ["Step Instruction (汇编单步)", "汇编单步", "Step Instruction"],
  ["Toggle Breakpoint", "切换断点", "Toggle Breakpoint"],
  ["Breakpoints…", "条件断点与观察点…", "Breakpoints…"],
  ["Call Stack & Locals", "调用栈与局部变量", "Call Stack & Locals"],
  ["Disassembly Window (反汇编)", "反汇编窗口", "Disassembly Window"],
  ["Memory Window (内存)", "内存窗口", "Memory Window"],

  // Peripherals / Tools / Git / Window / Help Menus
  ["System Viewer (CMSIS-SVD)", "系统外设视图 (CMSIS-SVD)", "System Viewer (CMSIS-SVD)"],
  ["Refresh SVD Registers", "刷新 SVD 寄存器", "Refresh SVD Registers"],
  ["New PowerShell Terminal", "新建 PowerShell 终端", "New PowerShell Terminal"],
  ["New CMD Terminal", "新建 CMD 终端", "New CMD Terminal"],
  ["Split Active Terminal", "拆分当前终端", "Split Active Terminal"],
  ["Command Palette…", "命令面板…", "Command Palette…"],
  ["Quick Open File / Symbol…", "快速打开文件 / 符号…", "Quick Open File / Symbol…"],
  ["MCP Authorization Queue", "MCP 授权队列", "MCP Authorization Queue"],
  ["Refresh USB Probes", "刷新 USB 探针", "Refresh USB Probes"],
  ["Source Control", "源代码管理", "Source Control"],
  ["New Branch…", "新建分支…", "New Branch…"],
  ["Reset Panel Layout", "重置面板布局", "Reset Panel Layout"],
  ["Close All Editor Tabs", "关闭所有编辑标签", "Close All Editor Tabs"],
  ["Focus Editor", "聚焦编辑器", "Focus Editor"],
  ["Focus Terminal", "聚焦终端", "Focus Terminal"],
  ["Doctor / Environment Info", "环境诊断信息", "Doctor / Environment Info"],
  ["Keyboard Shortcuts", "快捷键列表", "Keyboard Shortcuts"],
  ["About Rust MCU Studio", "关于 Rust MCU Studio", "About Rust MCU Studio"],

  // Topbar & Debug Controls
  ["文件与会话", "文件与会话", "File & Session"],
  ["工程与构建", "工程与构建", "Project & Build"],
  ["调试控制", "调试控制", "Debug Controls"],
  ["主菜单", "主菜单", "Main Menu"],
  ["侧栏切换", "侧栏切换", "Activity Bar"],
  ["新建文件", "新建文件", "New File"],
  ["打开工程", "打开工程", "Open Project"],
  ["保存", "保存", "Save"],
  ["保存 (Ctrl+S)", "保存 (Ctrl+S)", "Save (Ctrl+S)"],
  ["全部保存", "全部保存", "Save All"],
  ["后退 (Alt+←)", "后退 (Alt+←)", "Back (Alt+←)"],
  ["前进 (Alt+→)", "前进 (Alt+→)", "Forward (Alt+→)"],
  ["查找 (Ctrl+F)", "查找 (Ctrl+F)", "Find (Ctrl+F)"],
  ["快速打开 (Ctrl+P)", "快速打开 (Ctrl+P)", "Quick Open (Ctrl+P)"],
  ["命令", "命令", "Commands"],
  ["开始调试", "开始调试", "Start Debug"],
  ["退出调试", "退出调试", "Stop Debug"],
  ["不停机调试", "不停机调试", "Live Debug"],
  ["停机调试", "停机调试", "Halt Debug"],
  ["开始调试 - 不停机调试 (Ctrl+F5)", "开始调试 - 不停机调试 (Ctrl+F5)", "Start Live Debug (Ctrl+F5)"],
  ["选择调试启动模式", "选择调试启动模式", "Select Debug Mode"],
  ["调试启动模式", "调试启动模式", "Debug Start Mode"],
  ["切换底部面板 (Ctrl+J)", "切换底部面板 (Ctrl+J)", "Toggle Bottom Panel (Ctrl+J)"],
  ["切换明暗主题", "切换明暗主题", "Toggle Theme"],
  ["切换中英文", "切换语言 (中/EN)", "Switch Language (EN/中)"],
  ["构建", "构建", "Build"],
  ["构建 (F7)", "构建 (F7)", "Build (F7)"],
  ["重建", "重建", "Rebuild"],
  ["重建全部", "重建全部", "Rebuild All"],
  ["清理", "清理", "Clean"],
  ["清理产物", "清理产物", "Clean"],
  ["⏹ 终止", "⏹ 终止", "⏹ Stop"],
  ["终止当前构建", "终止当前构建", "Stop Build"],
  ["下载", "下载", "Download"],
  ["下载 (F8)", "下载 (F8)", "Download (F8)"],
  ["计划", "计划", "Plan"],
  ["只读下载计划", "只读下载计划", "Flash Plan (Read-Only)"],
  ["目标选项", "目标选项", "Options"],
  ["目标选项 (Alt+F7)", "目标选项 (Alt+F7)", "Options for Target (Alt+F7)"],
  ["继续", "继续", "Continue"],
  ["继续 / 运行 (F5)", "继续 / 运行 (F5)", "Continue (F5)"],
  ["暂停", "暂停", "Pause"],
  ["暂停执行并停核，保持调试连接 (F6)", "暂停执行并停核，保持调试连接 (F6)", "Pause Core (F6)"],
  ["跳过", "跳过", "Step Over"],
  ["单步跳过 (F10)", "单步跳过 (F10)", "Step Over (F10)"],
  ["跳入", "跳入", "Step Into"],
  ["单步跳入 (F11)", "单步跳入 (F11)", "Step Into (F11)"],
  ["跳出", "跳出", "Step Out"],
  ["单步跳出 / Step Out (Shift+F11)", "单步跳出 (Shift+F11)", "Step Out (Shift+F11)"],
  ["单步跳出 (Shift+F11)", "单步跳出 (Shift+F11)", "Step Out (Shift+F11)"],
  ["到光标", "到光标", "Run to Cursor"],
  ["运行到光标行 / Run to Cursor Line (Ctrl+F10)", "运行到光标行 (Ctrl+F10)", "Run to Cursor Line (Ctrl+F10)"],
  ["运行到光标行 (Ctrl+F10)", "运行到光标行 (Ctrl+F10)", "Run to Cursor Line (Ctrl+F10)"],
  ["指令", "指令", "Step Inst"],
  ["汇编单步 (单条指令)", "汇编单步（单条指令）", "Step Instruction"],
  ["复位", "复位", "Reset"],
  ["复位并停核 (Ctrl+Shift+F5)", "复位并停核 (Ctrl+Shift+F5)", "Reset & Halt (Ctrl+Shift+F5)"],
  ["停止", "停止", "Stop"],
  ["停止调试并断开会话 (Ctrl+F5)", "停止调试并断开会话 (Ctrl+F5)", "Stop Debug (Ctrl+F5)"],
  ["调用栈", "调用栈", "Call Stack"],
  ["调用栈与局部变量", "调用栈与局部变量", "Call Stack & Locals"],
  ["内存", "内存", "Memory"],

  // Activity Bar & Sidebars
  ["工程资源管理器", "工程资源管理器", "Project Explorer"],
  ["工程搜索", "工程搜索", "Search in Project"],
  ["工程搜索 (Ctrl+Alt+F)", "工程搜索 (Ctrl+Alt+F)", "Find in Files (Ctrl+Alt+F)"],
  ["Git 变更", "Git 变更", "Source Control"],
  ["DWARF 符号浏览器", "DWARF 符号浏览器", "DWARF Symbols"],
  ["外设寄存器", "外设寄存器", "Peripherals"],
  ["+组", "+组", "+Group"],
  ["+文件", "+文件", "+File"],
  ["新建 Group", "新建组", "New Group"],
  ["新建/添加文件", "新建/添加文件", "New / Add File"],
  ["Keil → CMake 导出向导", "Keil → CMake 导出向导", "Keil → CMake Wizard"],
  ["点击左上角文件夹打开 Keil 或 CMake 工程。", "点击左上角文件夹打开 Keil 或 CMake 工程。", "Click Open Project to load a Keil or CMake project."],
  ["符号浏览器 (ELF/AXF)", "符号浏览器 (ELF/AXF)", "Symbols (ELF/AXF)"],
  ["搜索变量…", "搜索变量…", "Filter symbols…"],
  ["搜索符号", "搜索符号", "Search symbols"],
  ["仅 RAM", "仅 RAM", "RAM only"],
  ["仅 32 位", "仅 32 位", "32-bit only"],
  ["尚未加载 ELF/AXF", "尚未加载 ELF/AXF", "No ELF/AXF loaded"],
  ["变量", "变量", "Symbol"],
  ["地址", "地址", "Address"],
  ["添加", "添加", "Add"],
  ["外设寄存器 (SVD)", "外设寄存器 (SVD)", "Peripherals (SVD)"],
  ["刷新", "刷新", "Refresh"],
  ["打开工程后自动解析 CMSIS-SVD。", "打开工程后自动解析 CMSIS-SVD。", "Open a project to load CMSIS-SVD."],
  ["选择外设", "选择外设", "Select peripheral"],
  ["过滤寄存器…", "过滤寄存器…", "Filter registers…"],
  ["过滤寄存器", "过滤寄存器", "Filter registers"],
  ["源代码管理", "源代码管理", "Source Control"],
  ["更改", "更改", "Changes"],
  ["打开工程后自动读取 Git 仓库与子模块。", "打开工程后自动读取 Git 仓库与子模块。", "Open a project to inspect Git repositories."],
  ["刷新 Git 状态与时间线", "刷新 Git 状态与时间线", "Refresh Git status"],
  ["提交信息…", "提交信息…", "Commit message…"],
  ["提交", "提交", "Commit"],
  ["分支", "分支", "Branch"],

  // Right Debug Sidebar
  ["核心寄存器 (Registers)", "核心寄存器", "Core Registers"],
  ["CPU 寄存器与局部变量", "CPU 寄存器与局部变量", "CPU Registers & Locals"],
  ["地址或 file:line", "地址或 file:line", "Address or file:line"],
  ["同步", "同步", "Sync"],
  ["调参", "调参", "Hot Tune"],
  ["运行模式", "运行模式", "Mode"],
  ["旧→新", "旧→新", "Old→New"],
  ["状态", "状态", "Status"],
  ["<输入变量名回车加入 Watch 1>", "<输入变量名回车加入 Watch 1>", "<Enter variable name for Watch 1>"],
  ["<输入变量名回车加入 Watch 2>", "<输入变量名回车加入 Watch 2>", "<Enter variable name for Watch 2>"],
  ["暂停/继续轮询", "暂停/继续轮询", "Pause / Resume Polling"],
  ["切换十进制/十六进制", "切换十进制/十六进制", "Toggle Dec / Hex"],
  ["导出 CSV", "导出 CSV", "Export CSV"],
  ["关闭", "关闭", "Close"],
  ["取消", "取消", "Cancel"],
  ["确认", "确认", "Confirm"],
  ["确定", "确定", "OK"],
  ["应用", "应用", "Apply"],
  ["创建", "创建", "Create"],

  // Bottom Panel Tabs & Controls
  ["问题", "问题", "Problems"],
  ["输出", "输出", "Output"],
  ["终端", "终端", "Terminal"],
  ["调试控制台", "调试控制台", "Debug Console"],
  ["搜索结果", "搜索结果", "Search Results"],
  ["反汇编", "反汇编", "Disassembly"],
  ["MCP 授权", "MCP 授权", "MCP Grants"],
  ["面板", "面板", "Panel"],
  ["清空输出", "清空输出", "Clear Output"],
  ["最大化或还原面板", "最大化或还原面板", "Maximize / Restore Panel"],
  ["关闭面板 (Ctrl+J)", "关闭面板 (Ctrl+J)", "Close Panel (Ctrl+J)"],
  ["关闭底部面板", "关闭底部面板", "Close Bottom Panel"],
  ["未启动终端", "未启动终端", "No terminal"],
  ["+ 新建", "+ 新建", "+ New"],
  ["◫ 拆分", "◫ 拆分", "◫ Split"],
  ["⌫ 清屏", "⌫ 清屏", "⌫ Clear"],
  ["🗑 终止", "🗑 终止", "🗑 Kill"],
  ["新建终端", "新建终端", "New Terminal"],
  ["拆分当前终端 (Ctrl+Shift+5)", "拆分当前终端 (Ctrl+Shift+5)", "Split Terminal (Ctrl+Shift+5)"],
  ["清空当前终端输出", "清空当前终端输出", "Clear Terminal"],
  ["终止当前终端 (Del)", "终止当前终端 (Del)", "Kill Terminal (Del)"],
  ["按 Ctrl+Alt+F 打开查找窗口，点击 Find All 在此显示 Keil 风格搜索结果（点击任意行跳转）。", "按 Ctrl+Alt+F 打开查找窗口，点击「查找全部」在此显示搜索结果（点击任意行跳转）。", "Press Ctrl+Alt+F to open Find in Files. Click Find All to list matches here."],
  ["0x08000200 (留空跟随 PC)", "0x08000200（留空跟随 PC）", "0x08000200 (blank = follow PC)"],
  ["跟随 PC", "跟随 PC", "Follow PC"],
  ["单条汇编指令步进", "单条汇编指令步进", "Step one instruction"],
  ["机器码", "机器码", "Bytes"],
  ["源码/符号", "源码/符号", "Source / Symbol"],
  ["读取", "读取", "Read"],
  ["级别", "级别", "Severity"],
  ["位置", "位置", "Location"],
  ["信息", "信息", "Message"],
  ["Agent 调参申请需本机一次性批准。", "代理调参申请需本机一次性批准。", "Agent tune requests require local one-time approval."],
  ["来源", "来源", "Source"],
  ["详情", "详情", "Detail"],
  ["操作", "操作", "Action"],
  ["▶ 启动 Trace", "▶ 启动跟踪", "▶ Start Trace"],
  ["清空", "清空", "Clear"],
  ["类型", "类型", "Type"],
  ["内容", "内容", "Data"],
  ["打开左侧工程文件开始编辑与浏览", "打开左侧工程文件开始编辑与浏览", "Open a file from Project Explorer to start editing"],
  ["从左侧工程树点击源文件打开，或按 Ctrl+O 打开文件…", "从左侧工程树点击源文件打开，或按 Ctrl+O 打开文件…", "Select a source file on the left, or press Ctrl+O to open a file…"],
  ["跳转到行 (Ctrl+G)", "跳转到行 (Ctrl+G)", "Go to Line (Ctrl+G)"],
  ["C/C++ 语言引擎状态（点击查看/重连）", "C/C++ 语言引擎状态（点击查看/重连）", "C/C++ Language Server Status (Click to inspect/reconnect)"],
  ["切换问题面板", "切换问题面板", "Toggle Problems Panel"],

  // Common Dialogs
  ["进入运行态调试 (Live Debug)", "进入运行态调试", "Start Live Debug"],
  ["探针", "探针", "Probe"],
  ["芯片型号", "芯片型号", "Device / Chip"],
  ["ELF / AXF 固件路径", "ELF / AXF 固件路径", "ELF / AXF Firmware Path"],
  ["安全白名单 TOML（可选，不填为纯只读）", "安全白名单 TOML（可选，留空为只读）", "Safety Whitelist TOML (optional, blank = read-only)"],
  ["留空则为只读模式", "留空则为只读模式", "Leave blank for read-only mode"],
  ["不停核连接并打开 Live Watch", "不停核连接并打开 Live Watch", "Attach Live (No-Halt) & Open Watch"],
  ["确认运行态热修改", "确认运行态热修改", "Confirm Live Hot-Tune"],
  ["确认写入并回读验证", "确认写入并回读验证", "Write & Verify Readback"],
  ["确认执行 Keil 构建", "确认执行 Keil 构建", "Confirm Keil Build"],
  ["本次会话记住此工程信任，后续按 F7 直接开始构建", "本次会话记住此工程信任，后续按 F7 直接开始构建", "Trust this project for this session (F7 builds immediately)"],
  ["信任并运行 UV4", "信任并运行 UV4", "Trust & Run UV4"],
  ["Find in Files（可拖动）", "在文件中查找（可拖动）", "Find in Files (Draggable)"],
  ["关闭查找窗口", "关闭查找窗口", "Close Find Dialog"],
  ["Find what:", "查找内容:", "Find what:"],
  ["File types:", "文件类型:", "File types:"],
  ["Look in:", "查找范围:", "Look in:"],
  ["Current Project (全部工程文件)", "当前工程（全部文件）", "Current Project (All files)"],
  ["Project Folder (整个目录)", "工程目录（整个文件夹）", "Project Folder (Entire directory)"],
  ["All Open Documents (已打开标签)", "已打开文件", "All Open Documents"],
  ["Current Document (当前文件)", "当前文件", "Current Document"],
  ["Find All", "查找全部", "Find All"],
  ["文件图标主题", "文件图标主题", "File Icon Theme"],
  ["导入主题", "导入主题", "Import Theme"],
  ["新建/添加文件到工程", "新建/添加文件到工程", "New / Add File to Project"],
  ["若磁盘不存在则自动创建", "若磁盘不存在则自动创建", "Create file on disk if missing"],
  ["浏览已有文件…", "浏览已有文件…", "Browse Existing File…"],
  ["输入变量名…", "输入变量名…", "Variable name…"],
  ["保存 (Ctrl+S)", "保存 (Ctrl+S)", "Save (Ctrl+S)"],
];

const REVERSE_MAP = new Map<string, { zh: string; en: string }>();
for (const [src, zh, en] of PAIRS) {
  const entry = { zh, en };
  REVERSE_MAP.set(src, entry);
  REVERSE_MAP.set(zh, entry);
  REVERSE_MAP.set(en, entry);
}

const origText = new WeakMap<Text, string>();
const origAttr = new WeakMap<Element, Map<string, string>>();
const SKIP_SELECTOR = "#rawBuildLog, #eventLog, #findResultsBox, #traceItmConsole, .monaco-editor, .xterm, #scope-plot, #scope-value-list, #scopeSymTree, #scopeChannelList, #scopeConnStatus, #scopeRecordInfo, #projectTree, #gitTimelineList, #svdRegList, code, pre, script, style, textarea";

let currentLocale: Locale = "zh";
let observer: MutationObserver | null = null;
let pendingFlush = false;
const localeCallbacks: Array<(locale: Locale) => void> = [];

export function getLocale(): Locale {
  return currentLocale;
}

export function t(zh: string, en: string): string {
  return currentLocale === "en" ? en : zh;
}

export function registerLocaleCallback(cb: (locale: Locale) => void): void {
  localeCallbacks.push(cb);
}

function lookupTranslation(raw: string, locale: Locale): string | null {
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

function shouldSkipElement(el: Element | null): boolean {
  if (!el) return true;
  if (el.closest(SKIP_SELECTOR)) return true;
  return false;
}

function translateTextNode(node: Text, locale: Locale, skipCheck = true): void {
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
    // Allow restoring exact original zh when switching back from en.
    const fromBase = lookupTranslation(base, "zh");
    if (fromBase !== null && fromBase !== cur) node.nodeValue = fromBase;
  }
}

const ATTRS = ["title", "aria-label", "placeholder"] as const;

function translateElementAttrs(el: Element, locale: Locale, skipCheck = true): void {
  if (skipCheck && shouldSkipElement(el)) return;
  let map = origAttr.get(el);
  if (!map) {
    map = new Map();
    origAttr.set(el, map);
  }
  for (const attr of ATTRS) {
    const val = el.getAttribute(attr);
    if (val === null) continue;
    if (!map.has(attr)) map.set(attr, val);
    const base = map.get(attr) ?? val;
    const target = lookupTranslation(base, locale) ?? lookupTranslation(val, locale);
    if (target !== null && target !== val) {
      el.setAttribute(attr, target);
    }
  }
}

export function translateDom(root: ParentNode = document.body, locale: Locale = currentLocale): void {
  if (!root) return;
  if (root instanceof Element) {
    if (shouldSkipElement(root)) return;
    translateElementAttrs(root, locale, false);
  }
  const walker = document.createTreeWalker(
    root,
    NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT,
    {
      acceptNode(node) {
        if (node.nodeType === Node.ELEMENT_NODE && (node as Element).matches(SKIP_SELECTOR)) {
          return NodeFilter.FILTER_REJECT;
        }
        return NodeFilter.FILTER_ACCEPT;
      },
    },
  );
  let node: Node | null;
  while ((node = walker.nextNode())) {
    if (node.nodeType === Node.TEXT_NODE) {
      translateTextNode(node as Text, locale, false);
    } else if (node.nodeType === Node.ELEMENT_NODE) {
      translateElementAttrs(node as Element, locale, false);
    }
  }
}

function updateToggleUi(locale: Locale): void {
  document.documentElement.lang = locale === "en" ? "en" : "zh-CN";
  document.documentElement.dataset.locale = locale;
  const btn = document.getElementById("langToggleBtn");
  if (btn) {
    btn.textContent = locale === "en" ? "中" : "EN";
    btn.title = locale === "en" ? "Switch to Chinese (中文)" : "切换为英文 (English)";
    btn.setAttribute("aria-label", btn.title);
  }
  const menuBtn = document.getElementById("menuLocaleBtn");
  if (menuBtn) {
    menuBtn.textContent = locale === "en" ? "Language: 中文 (Switch to Chinese)" : "切换语言：English";
  }
}

export function setLocale(locale: Locale): void {
  currentLocale = locale === "en" ? "en" : "zh";
  try {
    localStorage.setItem(STORAGE_KEY, currentLocale);
  } catch { /* ignore */ }
  updateToggleUi(currentLocale);
  translateDom(document.body, currentLocale);
  for (const cb of localeCallbacks) {
    try { cb(currentLocale); } catch { /* ignore */ }
  }
}

export function toggleLocale(): void {
  setLocale(currentLocale === "zh" ? "en" : "zh");
}

function startObserver(): void {
  if (observer || typeof MutationObserver === "undefined") return;
  const pendingNodes = new Set<Node>();
  observer = new MutationObserver((records) => {
    for (const rec of records) {
      if (rec.type === "characterData") {
        const parent = rec.target.parentElement;
        if (parent && !shouldSkipElement(parent)) pendingNodes.add(rec.target);
      } else if (rec.type === "childList") {
        if (rec.target instanceof Element && shouldSkipElement(rec.target)) continue;
        for (const added of rec.addedNodes) {
          if (added.nodeType === Node.ELEMENT_NODE) {
            if (!(added as Element).matches(SKIP_SELECTOR)) pendingNodes.add(added);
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
          translateTextNode(n as Text, currentLocale);
        } else if (n.nodeType === Node.ELEMENT_NODE) {
          translateDom(n as Element, currentLocale);
        }
      }
    });
  });
  observer.observe(document.body, {
    childList: true,
    subtree: true,
    characterData: true,
  });
}

export function initI18n(): void {
  let saved: string | null = null;
  try {
    saved = localStorage.getItem(STORAGE_KEY);
  } catch { /* ignore */ }
  currentLocale = saved === "en" ? "en" : "zh";
  updateToggleUi(currentLocale);
  translateDom(document.body, currentLocale);
  startObserver();
}
