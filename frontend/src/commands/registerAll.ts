import { openIconThemeDialog } from "../core/fileIcons";
import { setLocale, toggleLocale } from "../core/i18n";
import { $, activateTab, api, logEvent, openOutputPanel, setBottomPanelOpen, setOutputText, state, tsNow } from "../core/state";
import { refreshGrants, toggleBottomPanel, toggleSidebar } from "../core/shell";
import { commandRegistry } from "./registry";
import { openPalette } from "./palette";
import { openBreakpointsDialog } from "../debug/breakpointsDialog";
import { getMonacoEditor, toggleSourceBreakpoint } from "../editor/monaco";
import {
  closeActiveTab,
  closeAllTabs,
  navHistory,
  openEditorFile,
  promptGoToLine,
  saveAllDirtyFilesCommand,
  saveAllDirtyTabs,
  triggerGotoDefinition,
} from "../editor/tabs";
import { openFindInFilesDialog } from "../editor/find";
import { loadSvdTree } from "../debug/svd";
import { debugReset, runDebugAction, runToCursorLine, syncPeriodicDebugTimer } from "../debug/live";
import { cancelActiveBuild, requestBuild } from "../project/build";
import {
  executeFlashDownload,
  generateCompileCommands,
  indexCppProject,
  openAddFileDialog,
  openAddGroupDialog,
  openFlashEraseDialog,
  openNativeDialog,
  openNewFileDialog,
  showFlashPlan,
} from "../project/project";
import { openCreateBranchDialog } from "../project/git";
import { openPackInstallDialog } from "../project/packs";
import { openMigrateWizard } from "../project/migrate";
import { openCubeMxDialog } from "../project/cubemx";
import { openTargetOptions } from "../project/options";
import { openDriverSetup, refreshProbeDropdowns } from "../project/driverSetup";
import { createTerminal, focusActiveTerminalInput, openTerminalTab, splitActiveTerminal } from "../terminal/terminal";

export function registerAllCommands(): void {
  const sideSwitch = (id: string) => (document.querySelector(`[data-side="${id}"]`) as HTMLElement | null)?.click();
  const bottomSwitch = (id: string) => { setBottomPanelOpen(true); activateTab(id); };

  const cmds = [
    // File
    {
      id: "file.new", category: "File", title: "New File…", shortcut: "Ctrl+N",
      run: () => openNewFileDialog(),
    },
    { id: "file.open", category: "File", title: "Open Project…", run: () => openNativeDialog("project") },
    { id: "file.openProject", category: "File", title: "Open Project…", run: () => openNativeDialog("project") },
    { id: "file.openFile", category: "File", title: "Open File…", shortcut: "Ctrl+O", run: () => openNativeDialog("file") },
    { id: "file.save", category: "File", title: "Save All Modified", shortcut: "Ctrl+S", run: () => saveAllDirtyFilesCommand() },
    { id: "file.saveAll", category: "File", title: "Save All", run: () => saveAllDirtyTabs() },
    { id: "file.closeTab", category: "File", title: "Close Current Tab", run: () => closeActiveTab() },
    { id: "file.closeAllTabs", category: "File", title: "Close All Tabs", run: () => closeAllTabs() },
    { id: "file.exportCsv", category: "File", title: "Export Live CSV…", run: () => $("exportCsvBtn")?.click() },

    // Edit (single-file Find/Replace delegated to Monaco native inline widget; Find in Files uses floating dialog)
    {
      id: "edit.find", category: "Edit", title: "Find…", shortcut: "Ctrl+F",
      run: () => {
        const ed = getMonacoEditor();
        if (ed) { ed.focus(); ed.getAction("actions.find")?.run(); }
      },
    },
    {
      id: "edit.replace", category: "Edit", title: "Replace…", shortcut: "Ctrl+H",
      run: () => {
        const ed = getMonacoEditor();
        if (ed) { ed.focus(); ed.getAction("editor.action.startFindReplaceAction")?.run(); }
      },
    },
    { id: "edit.findInFiles", category: "Edit", title: "Find in Files…", shortcut: "Ctrl+Alt+F", run: () => openFindInFilesDialog() },
    { id: "edit.findNext", category: "Edit", title: "Find Next", shortcut: "F3", run: () => getMonacoEditor()?.getAction("editor.action.nextMatchFindAction")?.run() },
    { id: "edit.findPrev", category: "Edit", title: "Find Previous", shortcut: "Shift+F3", run: () => getMonacoEditor()?.getAction("editor.action.previousMatchFindAction")?.run() },
    { id: "edit.gotoLine", category: "Edit", title: "Go to Line…", shortcut: "Ctrl+G", run: () => promptGoToLine() },
    { id: "edit.gotoDef", category: "Edit", title: "Go to Definition / Header", shortcut: "F12", run: () => triggerGotoDefinition() },
    { id: "edit.gotoSymbol", category: "Edit", title: "Go to Symbol in File…", shortcut: "@", run: () => openPalette("@") },
    { id: "edit.navBack", category: "Edit", title: "Navigate Back", shortcut: "Alt+←", run: () => navHistory(-1) },
    { id: "edit.navFwd", category: "Edit", title: "Navigate Forward", shortcut: "Alt+→", run: () => navHistory(1) },

    // View
    { id: "view.explorer", category: "View", title: "Project Explorer", run: () => sideSwitch("side-explorer") },
    { id: "view.symbols", category: "View", title: "Symbols (ELF/AXF)", run: () => sideSwitch("side-symbols") },
    { id: "view.svd", category: "View", title: "Peripheral Registers (SVD)", run: () => { sideSwitch("side-svd"); loadSvdTree(); } },
    { id: "view.git", category: "View", title: "Git Source Control", shortcut: "Ctrl+Shift+G", run: () => sideSwitch("side-git") },
    { id: "view.toggleSidebar", category: "View", title: "Toggle Primary Side Bar", shortcut: "Ctrl+B", run: () => toggleSidebar() },
    { id: "view.packs", category: "View", title: "CMSIS Packs / RTE", run: () => sideSwitch("side-packs") },
    { id: "view.output", category: "View", title: "Build Output", run: () => bottomSwitch("btab-output") },
    { id: "view.terminal", category: "View", title: "Terminal (PowerShell / CMD)", run: () => openTerminalTab() },
    {
      id: "view.callStack", category: "View", title: "Call Stack Window",
      run: () => {
        if (state.activeSession) activateTab("rtab-callstack");
        else logEvent("请先进入调试模式以查看 Call Stack + Locals。", "info");
      },
    },
    {
      id: "view.periodicUpdate", category: "View", title: "Periodic Window Update",
      run: () => {
        state.periodicWindowUpdate = !state.periodicWindowUpdate;
        try { localStorage.setItem("mcu-ide-periodic-update", String(state.periodicWindowUpdate)); } catch { /* ignore */ }
        const btn = $("menuPeriodicUpdateBtn");
        if (btn) btn.textContent = state.periodicWindowUpdate ? "✓ Periodic Window Update" : "Periodic Window Update";
        syncPeriodicDebugTimer();
        logEvent(`Periodic Window Update: ${state.periodicWindowUpdate ? "ON" : "OFF"}`, "info");
      },
    },
    { id: "view.trace", category: "View", title: "SWO/ITM Trace", run: () => bottomSwitch("btab-trace") },
    { id: "view.problems", category: "View", title: "Problems (问题)", run: () => bottomSwitch("btab-problems") },
    { id: "view.togglePanel", category: "View", title: "Toggle Bottom Panel", shortcut: "Ctrl+J", run: () => toggleBottomPanel() },
    { id: "view.iconTheme", category: "Preferences", title: "File Icon Theme (文件图标主题)…", run: () => openIconThemeDialog() },
    { id: "view.toggleLocale", category: "Preferences", title: "Toggle Language (中文 / English)", run: () => toggleLocale() },
    { id: "view.localeZh", category: "Preferences", title: "Language: 中文 (Chinese)", run: () => setLocale("zh") },
    { id: "view.localeEn", category: "Preferences", title: "Language: English (英文)", run: () => setLocale("en") },
    { id: "view.toggleTheme", category: "View", title: "Toggle Dark / Light Theme", run: () => $("themeToggleBtn")?.click() },

    // Project
    { id: "project.options", category: "Project", title: "Options for Target…", shortcut: "Alt+F7", run: () => openTargetOptions() },
    { id: "project.newGroup", category: "Project", title: "New Project Group…", run: () => openAddGroupDialog() },
    { id: "project.addFile", category: "Project", title: "Add File to Group…", run: () => openAddFileDialog(undefined, true) },
    { id: "project.cubemx", category: "Project", title: "STM32CubeMX 配置联动…", run: () => openCubeMxDialog() },
    { id: "project.migrateCmake", category: "Project", title: "Migrate Keil → CMake…", run: () => openMigrateWizard() },
    { id: "git.newBranch", category: "Git", title: "New Branch…", run: () => openCreateBranchDialog() },
    { id: "packs.install", category: "Packs", title: "Install CMSIS Pack…", run: () => openPackInstallDialog("") },
    {
      id: "project.driverSetup", category: "Project", title: "Target Driver Setup…",
      run: () => openTargetOptions().then(() => { if (state.targetOptions) openDriverSetup("tds-tab-debug"); }),
    },
    { id: "project.build", category: "Project", title: "Build Target", shortcut: "F7", run: () => requestBuild(false, "build") },
    { id: "project.rebuild", category: "Project", title: "Rebuild All Target Files", run: () => requestBuild(false, "rebuild") },
    { id: "project.clean", category: "Project", title: "Clean Targets", run: () => requestBuild(false, "clean") },
    { id: "project.stopBuild", category: "Project", title: "Stop Build", run: () => cancelActiveBuild() },
    { id: "project.reindex", category: "Project", title: "Rebuild C/C++ Index", run: () => indexCppProject(true) },
    { id: "project.compileCommands", category: "Project", title: "Generate compile_commands.json", run: () => generateCompileCommands() },

    // Flash
    { id: "flash.download", category: "Flash", title: "Download (烧录下载)", shortcut: "F8", run: () => executeFlashDownload() },
    { id: "flash.plan", category: "Flash", title: "Download Plan (Read-Only)…", run: () => showFlashPlan() },
    { id: "flash.erase", category: "Flash", title: "Erase Flash (擦除芯片)…", run: () => openFlashEraseDialog() },
    {
      id: "flash.configure", category: "Flash", title: "Configure Flash Tools…",
      run: () => openTargetOptions().then(() => { if (state.targetOptions) openDriverSetup("tds-tab-flash"); }),
    },

    // Debug
    { id: "debug.toggle", category: "Debug", title: "Start / Stop Live Debug", shortcut: "Ctrl+F5", run: () => $("debugToggleBtn")?.click() },
    { id: "debug.halt", category: "Debug", title: "Halt Core (暂停)", shortcut: "F6", run: () => runDebugAction("halt") },
    { id: "debug.reset", category: "Debug", title: "Reset CPU (重置并停核)", shortcut: "Ctrl+Shift+F5", run: () => debugReset(true) },
    { id: "debug.resetAndRun", category: "Debug", title: "Reset & Run (重置并运行)", run: () => debugReset(false) },
    { id: "debug.continue", category: "Debug", title: "Run / Continue (继续)", shortcut: "F5", run: () => runDebugAction("continue") },
    { id: "debug.stepOver", category: "Debug", title: "Step Over (单步跳过)", shortcut: "F10", run: () => runDebugAction("step_over") },
    { id: "debug.stepIn", category: "Debug", title: "Step Into (单步跳入)", shortcut: "F11", run: () => runDebugAction("step_in") },
    { id: "debug.stepOut", category: "Debug", title: "Step Out (单步跳出)", shortcut: "Shift+F11", run: () => runDebugAction("step_out") },
    { id: "debug.runToCursor", category: "Debug", title: "Run to Cursor Line (运行到光标行)", shortcut: "Ctrl+F10", run: () => runToCursorLine() },
    { id: "debug.step", category: "Debug", title: "Step Instruction (汇编单步)", run: () => runDebugAction("step") },
    {
      id: "debug.toggleBreakpoint", category: "Debug", title: "Toggle Breakpoint", shortcut: "F9",
      run: () => {
        const ed = getMonacoEditor();
        const pos = ed?.getPosition();
        if (state.activeTabPath && pos?.lineNumber) {
          toggleSourceBreakpoint(state.activeTabPath, pos.lineNumber);
        }
      },
    },
    {
      id: "debug.breakpoints", category: "Debug", title: "Breakpoints…", shortcut: "Ctrl+Shift+B",
      run: () => openBreakpointsDialog(),
    },
    { id: "debug.w1", category: "Debug", title: "Watch 1", run: () => { if (state.activeSession) activateTab("rtab-w1"); } },
    { id: "debug.w2", category: "Debug", title: "Watch 2", run: () => { if (state.activeSession) activateTab("rtab-w2"); } },
    { id: "debug.tune", category: "Debug", title: "Hot Tuning (调参)", run: () => { if (state.activeSession) activateTab("rtab-tune"); } },
    { id: "debug.callstack", category: "Debug", title: "Call Stack & Locals", run: () => { if (state.activeSession) activateTab("rtab-callstack"); } },
    { id: "debug.disasm", category: "Debug", title: "Disassembly Window (反汇编)", run: () => bottomSwitch("btab-disasm") },
    { id: "debug.memory", category: "Debug", title: "Memory Window (内存)", run: () => bottomSwitch("btab-memory") },

    // Peripherals
    { id: "periph.svd", category: "Peripherals", title: "System Viewer (CMSIS-SVD)", run: () => { sideSwitch("side-svd"); loadSvdTree(); } },
    { id: "periph.refresh", category: "Peripherals", title: "Refresh SVD Registers", run: () => loadSvdTree() },

    // Tools
    { id: "tools.termPs", category: "Tools", title: "New PowerShell Terminal", run: () => openTerminalTab().then(() => createTerminal("powershell", false)) },
    { id: "tools.termCmd", category: "Tools", title: "New CMD Terminal", run: () => openTerminalTab().then(() => createTerminal("cmd", false)) },
    { id: "tools.termSplit", category: "Tools", title: "Split Active Terminal", shortcut: "Ctrl+Shift+5", run: () => openTerminalTab().then(() => splitActiveTerminal()) },
    { id: "tools.quickOpen", category: "Tools", title: "Quick Open File / Symbol…", shortcut: "Ctrl+P", run: () => openPalette("") },
    { id: "tools.palette", category: "Tools", title: "Command Palette…", shortcut: "Ctrl+Shift+P", run: () => openPalette(">") },
    { id: "tools.auth", category: "Tools", title: "MCP Authorization Queue", run: () => { bottomSwitch("btab-auth"); refreshGrants(); } },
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
      },
    },
    { id: "win.closeAll", category: "Window", title: "Close All Editor Tabs", run: () => closeAllTabs() },
    { id: "win.focusEditor", category: "Window", title: "Focus Editor", run: () => getMonacoEditor()?.focus() },
    { id: "win.focusTerminal", category: "Window", title: "Focus Terminal", run: () => openTerminalTab().then(focusActiveTerminalInput) },

    // Help
    {
      id: "help.doctor", category: "Help", title: "Doctor / Environment Info",
      run: () => {
        openOutputPanel();
        api("/api/doctor").then(({ json }) => {
          setOutputText(`[${tsNow()}] *** Rust MCU Studio Environment (Doctor) ***\n${JSON.stringify(json, null, 2)}`);
        });
      },
    },
    {
      id: "help.shortcuts", category: "Help", title: "Keyboard Shortcuts",
      run: () => {
        openOutputPanel();
        const lines = ["Rust MCU Studio 快捷键 (由 CommandRegistry 动态生成):"];
        for (const c of commandRegistry.listCommands()) {
          if (c.shortcut) {
            lines.push(`  ${c.shortcut.padEnd(16)} ${c.category}: ${c.title} (${c.id})`);
          }
        }
        setOutputText(lines.join("\n"));
      },
    },
    {
      id: "help.checkUpdate", category: "Help", title: "Check for Updates",
      run: async () => {
        const { json } = await api("/api/app/update/check");
        if (!json.ok) {
          window.alert(`检查更新失败：${json.error?.message || "未知错误"}`);
          return;
        }
        const info = json.data;
        if (!info?.supported) {
          window.alert("当前运行模式不支持应用内自动更新（请使用桌面版安装包）。");
          return;
        }
        if (!info.available) {
          window.alert(`当前已是最新版本 (${info.currentVersion})。`);
          return;
        }
        const dirtyHint = state.openTabs.some((t) => t.dirty) ? "\n\n注意：当前有未保存文件，更新后将重启应用。" : "";
        const notes = info.notes ? `\n\n更新说明：\n${info.notes}` : "";
        if (!window.confirm(`发现新版本 ${info.version}（当前 ${info.currentVersion}）。${notes}${dirtyHint}\n\n是否立即下载并安装更新？`)) {
          return;
        }
        openOutputPanel();
        setOutputText(`[${tsNow()}] *** Downloading update ${info.version} ***\n请稍候，下载校验完成后将自动安装并重启...`);
        const { json: inst } = await api("/api/app/update/install", { method: "POST" });
        if (!inst.ok) {
          setOutputText(`[${tsNow()}] *** Update failed ***\n${inst.error?.message || "未知错误"}`);
          window.alert(`更新失败：${inst.error?.message || "未知错误"}`);
        }
      },
    },
    {
      id: "help.about", category: "Help", title: "About Rust MCU Studio",
      run: () => window.alert("Rust MCU Studio\nWindows-first 嵌入式 IDE · Monaco Editor · clangd LSP · ConPTY 终端 · 无停核 Live Watch"),
    },
  ];

  for (const c of cmds) commandRegistry.registerCommand(c);

  const notInMonaco = (e: KeyboardEvent) => !Boolean((e.target as HTMLElement | null)?.closest?.(".monaco-editor"));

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
