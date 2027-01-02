import { getIconApi, initFileIcons, registerIconRefreshCallback } from "./core/fileIcons";
import { getLocale, initI18n, setLocale, t, toggleLocale } from "./core/i18n";
import { $, activateTab, api, appendOutputLine, logEvent, openOutputPanel, saveRunConfig, setBottomPanelOpen, setOutputText, state, tsNow } from "./core/state";
import {
  initActivityBar,
  initDialogClosedByFallback,
  initTabs,
  initTheme,
  loadDoctor,
  refreshGrants,
  setDebugMode,
  syncDebugModeUi,
  toggleBottomPanel,
} from "./core/shell";
import { commandRegistry } from "./commands/registry";
import { registerAllCommands } from "./commands/registerAll";
import { initMenubar } from "./commands/menubar";
import { highlightPaletteIndex, openPalette, renderPaletteItems } from "./commands/palette";
import { initMonacoEditor, renderBreakpointsList } from "./editor/monaco";
import { lspClient } from "./editor/lsp";
import { navHistory, promptGoToLine, renderEditorTabs, syncEditorView } from "./editor/tabs";
import { checkExternalChanges } from "./editor/externalSync";
import { hideFindDialog, initFindEvents, isFindDialogOpen, openFindInFilesDialog } from "./editor/find";
import { initBreakpointsDialog } from "./debug/breakpointsDialog";
import { initDebugEvents, refreshLiveStatus, startDebugSession } from "./debug/live";
import { initTraceEvents } from "./debug/trace";
import { loadSvdTree, renderSvdRegisters } from "./debug/svd";
import {
  executeFlashDownload,
  initFlashDownloadEvents,
  initFlashEraseEvents,
  initTreeEvents,
  inspectProject,
  loadGitStatus,
  loadPacks,
  renderProjectTree,
  showFlashPlan,
  switchActiveTarget,
} from "./project/project";
import { loadWorkspaceMemory } from "./core/workspaceMemory";
import { initGitEvents } from "./project/git";
import { initPacksEvents } from "./project/packs";
import { initCubeMxEvents } from "./project/cubemx";
import { initMigrateEvents } from "./project/migrate";
import { cancelActiveBuild, consumePendingTrustBuildMode, requestBuild } from "./project/build";
import { initTargetOptionsEvents, openTargetOptions } from "./project/options";
import { initFileOptionsEvents } from "./project/fileOptions";
import { initFolderSetupEvents } from "./project/folderSetup";
import { initDriverSetupEvents } from "./project/driverSetup";
import { initTerminal } from "./terminal/terminal";
import { initScope } from "./scope/scope";

function initEvents(): void {
  document.querySelectorAll<HTMLButtonElement>(".topbar [data-cmd]").forEach((button) => {
    button.addEventListener("click", () => commandRegistry.execute(button.dataset.cmd!));
  });
  $("targetSelect").addEventListener("change", async (e: any) => {
    await switchActiveTarget(e.target.value);
  });
  $("buildBtn").addEventListener("click", () => requestBuild(false, "build"));
  $("rebuildBtn").addEventListener("click", () => requestBuild(false, "rebuild"));
  $("cleanBtn").addEventListener("click", () => requestBuild(false, "clean"));
  $("cancelBuildBtn").addEventListener("click", cancelActiveBuild);
  $("flashPlanBtn").addEventListener("click", showFlashPlan);
  $("flashDownloadBtn")?.addEventListener("click", executeFlashDownload);
  $("packsBtn").addEventListener("click", () => {
    (document.querySelector('[data-side="side-packs"]') as HTMLElement | null)?.click();
    loadPacks();
  });
  $("targetOptionsBtn").addEventListener("click", () => openTargetOptions());
  $("paletteBtn").addEventListener("click", () => openPalette(""));
  syncDebugModeUi();
  ($("debugModeMenu")?.querySelectorAll("[data-debug-mode]") as NodeListOf<HTMLButtonElement> | undefined)?.forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.debugMode === "halt" ? "halt" : "live";
      state.debugStartMode = mode;
      state.runConfig.debug_mode = mode;
      saveRunConfig();
      syncDebugModeUi();
      try { ($("debugModeMenu") as any)?.hidePopover?.(); } catch { /* ignore */ }
      logEvent(`已切换调试模式：${mode === "halt" ? "停机调试 (Halted)" : "不停机调试 (Live / Halt=0)"}`);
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
          body: JSON.stringify({ session_id: state.activeSession?.session_id }),
        });
        if (!json.ok) {
          const code = json.error?.code || "";
          if (code === "ProbeDisconnected" || code === "SessionStale" || code === "NotFound") {
            appendOutputLine(`会话已失效 (${code})，正在退出调试视图。`);
          } else {
            throw new Error(json.error?.message || "未确认断开");
          }
        }
      } catch (error) {
        const msg = String(error);
        if (msg.includes("Failed to fetch") || msg.includes("NetworkError")) {
          appendOutputLine(`后端连接已中断，强制退出调试视图：${error}`);
        } else {
          appendOutputLine(`退出调试失败，保留当前会话视图：${error}`);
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
    $("maximizePanelBtn").textContent = expanded ? "⌄" : "⌃";
  });
  $("closeBottomBtn").addEventListener("click", () => setBottomPanelOpen(false));
  $("clearOutputBtn").addEventListener("click", () => setOutputText(""));
  $("statusPanelBtn").addEventListener("click", toggleBottomPanel);
  $("statusProblemsBtn").addEventListener("click", () => { setBottomPanelOpen(true); activateTab("btab-problems"); });
  $("cursorStatus").addEventListener("click", promptGoToLine);
  $("editorDiagClose").addEventListener("click", () => { $("editorDiagBanner").hidden = true; });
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

  // Command Palette
  $("paletteInput").addEventListener("input", renderPaletteItems);
  $("paletteInput").addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === "ArrowDown") { e.preventDefault(); highlightPaletteIndex(state.paletteIndex + 1); }
    else if (e.key === "ArrowUp") { e.preventDefault(); highlightPaletteIndex(state.paletteIndex - 1); }
    else if (e.key === "Enter") {
      e.preventDefault();
      const item = state.paletteItems[state.paletteIndex];
      if (item) { ($("paletteDialog") as HTMLDialogElement).close(); item.run(); }
    }
  });

  // SVD Explorer & Git & Auth Grants
  $("refreshSvdBtn").addEventListener("click", () => loadSvdTree());
  $("svdPeriphSelect").addEventListener("change", (e: any) => loadSvdTree(e.target.value));
  $("svdFilterInput").addEventListener("input", renderSvdRegisters);
  $("refreshGitBtn").addEventListener("click", loadGitStatus);
  $("refreshGrantsBtn").addEventListener("click", refreshGrants);
  $("btab-auth")?.addEventListener("click", () => void refreshGrants());

  // LSP status badge
  $("lspStatus")?.addEventListener("click", async () => {
    if (state.project?.project_path && lspClient.available && !lspClient.ready) {
      await lspClient.connect(state.project.project_path, state.activeTarget?.name);
      return;
    }
    const { json } = await api("/api/lang/lsp/status");
    openOutputPanel();
    if (json.ok && json.data?.available) {
      setOutputText(`[${tsNow()}] *** C/C++ LSP Engine: clangd ***\nPath: ${json.data.path}\nConnected: ${lspClient.ready}`);
    } else {
      setOutputText(`[${tsNow()}] *** C/C++ LSP Engine: Built-in cpp_index fallback ***\n未检测到本机 clangd。\n安装 LLVM clangd 后可自动升级为语义级补全/悬停/跳转/重构：\n  winget install LLVM.LLVM`);
    }
  });

  // Mouse Back / Forward side buttons (XButton1 / XButton2)
  for (const evName of ["mousedown", "mouseup", "auxclick"]) {
    window.addEventListener(evName, (e: any) => {
      if (e.button === 3 || e.button === 4) {
        e.preventDefault();
        e.stopPropagation();
        if (evName === "mouseup") navHistory(e.button === 3 ? -1 : 1);
      }
    }, true);
  }

  // Prevent browser Back button from leaving IDE; step code nav history instead
  try {
    window.history.pushState({ mcuGuard: true }, "");
    window.addEventListener("popstate", () => {
      if (state.navBack.length) navHistory(-1);
      window.history.pushState({ mcuGuard: true }, "");
    });
  } catch { /* ignore in restricted history contexts */ }

  // Unified global keybinding dispatch through CommandRegistry (capture phase beats Monaco/xterm widgets)
  window.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Escape" && isFindDialogOpen()) {
      e.preventDefault();
      e.stopPropagation();
      hideFindDialog();
      return;
    }
    commandRegistry.dispatchKeyEvent(e);
  }, true);

  window.addEventListener("beforeunload", (e: BeforeUnloadEvent) => {
    if (state.openTabs.some((t) => t.dirty) || state.isBuilding || Boolean(state.activeSession)) {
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
  }, 3000);
}

// Expose plugin extension surface on window
window.mcuStudio = {
  commands: commandRegistry,
  state,
  api,
  icons: getIconApi(),
  i18n: { getLocale, setLocale, toggleLocale, t },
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
