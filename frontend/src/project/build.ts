import { $, api, appendOutputLine, el, logEvent, normalizePathKey, openOutputPanel, setOutputText, state, tsNow } from "../core/state";
import { applyDiagnosticsToAllModels } from "../editor/monaco";
import { openEditorFile, saveAllDirtyTabs } from "../editor/tabs";
import { invalidatePendingSymbolLoads, loadSymbols, syncFirmwareMatchUi } from "../debug/live";
import { rebindScopeChannelsForElf } from "../scope/scope";
import { refreshMemoryUsage } from "./project";

let activeBuildJobId: string | null = null;
let pendingTrustBuildMode = "build";

export function consumePendingTrustBuildMode(): string {
  const mode = pendingTrustBuildMode || "build";
  pendingTrustBuildMode = "build";
  return mode;
}

export function resetBuildOutputForSwitch(): void {
  pendingTrustBuildMode = "build";
  clearBuildTimers();
  activeBuildJobId = null;
  setBuildingUi(false);
  state.lastBuildLog = "";
  setOutputText("");
  if ($("buildOutputStatus")) $("buildOutputStatus").textContent = "";
  renderDiagnostics([]);
}

function isUnderDir(fileKey: string, dirKey: string): boolean {
  return dirKey.length > 0 && (fileKey === dirKey || fileKey.startsWith(`${dirKey}\\`));
}

function parentDirKey(key: string): string {
  const idx = key.lastIndexOf("\\");
  return idx > 0 ? key.slice(0, idx) : key;
}

export function isTabInBuildProject(tabPath: string, projectPath: string): boolean {
  const tabKey = normalizePathKey(tabPath);
  const projKey = normalizePathKey(projectPath);
  if (!tabKey || !projKey) return false;
  if (tabKey === projKey) return true;

  if (state.project && normalizePathKey(state.project.project_path) === projKey) {
    if (isUnderDir(tabKey, normalizePathKey(state.project.base_dir))) return true;
    const targets: any[] = state.project.targets || [];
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

function isBuildContextActive(projectKey: string, targetName: string): boolean {
  if (normalizePathKey(state.project?.project_path || "") !== projectKey) return false;
  if (!targetName) return true;
  return (state.activeTarget?.name || "") === targetName;
}

function clearStaleArtifactState(statusText: string): void {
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

export function applyBuildRecordResult(rec: any, buildMode: string, projectKey?: string, targetName?: string): void {
  if (projectKey && !isBuildContextActive(projectKey, targetName || "")) {
    if (normalizePathKey(state.project?.project_path || "") === projectKey && targetName) {
      const matchedTarget = (state.project?.targets || []).find((t: any) => t.name === targetName);
      if (matchedTarget) {
        matchedTarget.artifact_candidates = rec?.succeeded && buildMode !== "clean" && rec.artifact?.elf_path
          ? [rec.artifact.elf_path]
          : [];
      }
    }
    logEvent(`旧 Target (${targetName || "default"}) 构建已结束，当前已切换，保留当前 Target 的 ELF 与符号。`, "info");
    return;
  }
  if (rec?.succeeded && buildMode !== "clean" && rec.artifact?.elf_path) {
    state.elfPath = rec.artifact.elf_path;
    if (state.activeTarget) state.activeTarget.artifact_candidates = [rec.artifact.elf_path];
    loadSymbols();
    void rebindScopeChannelsForElf(rec.artifact.elf_path);
  } else {
    clearStaleArtifactState(rec?.succeeded ? "未生成 ELF/AXF" : "构建失败：已清除旧 ELF 引用");
  }
}

export function setBuildingUi(active: boolean, elapsedSec = 0): void {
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
    $("buildLabel").textContent = `构建中 ${elapsedSec.toFixed(1)}s`;
    status.textContent = `Building… ${elapsedSec.toFixed(1)}s`;
    bar.textContent = `🔨 Building ${elapsedSec.toFixed(1)}s`;
    bar.hidden = false;
  } else {
    btn.classList.remove("is-building");
    $("buildLabel").textContent = "构建";
    bar.hidden = true;
  }
}

export async function cancelActiveBuild(): Promise<void> {
  if (!state.isBuilding) return;
  const { json } = await api("/api/project/build/cancel", {
    method: "POST",
    body: JSON.stringify({ job_id: activeBuildJobId || undefined }),
  });
  if (json.ok) {
    appendOutputLine(`\n[${tsNow()}] *** Build cancellation requested… ***`);
    logEvent("Build cancellation requested.");
  } else {
    logEvent(`Cancel failed: ${json.error?.message || "error"}`, "error");
  }
}

export function clearBuildTimers(): void {
  if (state.buildJobTimer) { clearInterval(state.buildJobTimer); state.buildJobTimer = null; }
  if (state.buildTickTimer) { clearInterval(state.buildTickTimer); state.buildTickTimer = null; }
}

export function renderDiagnostics(diags: any[]): void {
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
      onclick: () => { if (d.file) openEditorFile(d.file, d.line || 1, d); },
    }, [
      el("td", { class: d.severity === "error" ? "sev-error" : "sev-warning", text: d.severity }),
      el("td", { class: "mono", text: d.file ? `${d.file}:${d.line || ""}` : "linker" }),
      el("td", { text: d.message }),
    ]));
  }
  $("statusProblemsBtn").textContent = `⊗ ${state.diagErrors}  ⚠ ${state.diagWarnings}`;
  applyDiagnosticsToAllModels();
}

export async function requestBuild(forceTrusted = false, buildMode = "build"): Promise<void> {
  if (state.isBuilding) return;
  const path = state.project?.project_path;
  const target = $("targetSelect").value || undefined;
  if (!path) {
    openOutputPanel();
    appendOutputLine(`[${tsNow()}] *** Build aborted: 请先打开一个 .uvprojx、.csolution.yml 或 CMake 工程 ***`);
    return;
  }
  const buildProjectKey = normalizePathKey(path);
  const buildTargetName = target || state.activeTarget?.name || "";
  const trusted = Boolean(forceTrusted || state.trustedProjects.has(path));

  // Auto-save only dirty editor tabs belonging to the project being built
  const { savedNames: autoSaved, failedNames } = await saveAllDirtyTabs((tab) => isTabInBuildProject(tab.path, path));
  if (failedNames.length > 0) {
    openOutputPanel();
    appendOutputLine(`[${tsNow()}] *** Build aborted: 文件保存取消或失败 (${failedNames.join(", ")}) ***`);
    $("buildOutputStatus").textContent = "Aborted";
    logEvent(`Build aborted due to unsaved/conflicting file(s): ${failedNames.join(", ")}`, "error");
    return;
  }

  openOutputPanel();
  const autoSaveLine = autoSaved.length ? `[${tsNow()}] Auto-saved: ${autoSaved.join(", ")}\n` : "";
  const header = `[${tsNow()}] *** ${buildMode.toUpperCase()} started: Project '${path}', Target '${target || "default"}' ***\n`;
  setOutputText(header + autoSaveLine + (trusted ? "Invoking toolchain…\n" : "等待用户确认构建信任…\n"));
  $("buildOutputStatus").textContent = trusted ? "Starting…" : "Awaiting trust…";

  const { json } = await api("/api/project/build/start", {
    method: "POST",
    body: JSON.stringify({ path, target, mode: buildMode, trusted }),
  });

  if (!trusted && !json.ok && json.error?.code === "UNAUTHORIZED") {
    const d = json.error.details || {};
    pendingTrustBuildMode = buildMode;
    $("buildDialogBody").textContent = `工具:   ${d.tool_path || "toolchain"}\n目录:   ${d.working_dir || ""}\nTarget: ${d.target_or_preset || ""}\n模式:   ${buildMode}\n脚本数: ${(d.scripts || []).length}`;
    ($("buildDialog") as HTMLDialogElement).showModal();
    return;
  }
  if (!json.ok) {
    appendOutputLine(`*** ${buildMode.toUpperCase()} failed to start: ${json.error?.message || "unknown"} ***`);
    $("buildOutputStatus").textContent = "Failed";
    logEvent(`Build error: ${json.error?.message || "failed"}`, "error");
    return;
  }

  const activeCtx = () => isBuildContextActive(buildProjectKey, buildTargetName);
  const sameProject = () => normalizePathKey(state.project?.project_path || "") === buildProjectKey;

  if (json.data?.completed && json.data?.record) {
    const rec = json.data.record;
    if (activeCtx()) {
      state.lastBuildLog = rec.raw_log || "";
      setOutputText(header + autoSaveLine + state.lastBuildLog);
      renderDiagnostics(rec.diagnostics);
      appendOutputLine(`\n*** ${buildMode.toUpperCase()} ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${rec.exit_summary}) ***`);
      $("buildOutputStatus").textContent = rec.succeeded ? "OK" : "ERR";
    }
    applyBuildRecordResult(rec, buildMode, buildProjectKey, buildTargetName);
    if (activeCtx()) {
      refreshMemoryUsage();
    }
    return;
  }

  const { job_id, tool_path, working_dir } = json.data;
  activeBuildJobId = job_id;
  const startBanner = [
    `[${tsNow()}] *** Build started: Project '${path}', Target '${json.data.target}' ***`,
    ...(autoSaved.length ? [`Auto-saved: ${autoSaved.join(", ")}`] : []),
    `Tool: ${tool_path}`,
    `WorkDir: ${working_dir}`,
    `------------------------------------------------------------`,
    "",
  ].join("\n");
  setOutputText(startBanner);

  state.buildStartMs = Date.now();
  setBuildingUi(true, 0);
  clearBuildTimers();

  state.buildTickTimer = window.setInterval(() => {
    setBuildingUi(true, (Date.now() - state.buildStartMs) / 1000);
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
    if (data.live_log && activeCtx()) setOutputText(startBanner + data.live_log);
    if (!data.running) {
      clearBuildTimers();
      activeBuildJobId = null;
      setBuildingUi(false);
      if (data.cancelled) {
        if (activeCtx()) {
          appendOutputLine(`\n*** Build CANCELLED by user ***`);
          $("buildOutputStatus").textContent = "Cancelled";
          clearStaleArtifactState("构建已取消：已清除旧 ELF 引用");
        }
        logEvent("Build cancelled by user.");
      } else if (data.record) {
        const rec = data.record;
        const sec = (rec.duration_ms / 1000).toFixed(2);
        if (activeCtx()) {
          state.lastBuildLog = rec.raw_log || data.live_log || "";
          setOutputText(startBanner + state.lastBuildLog);
          renderDiagnostics(rec.diagnostics);
          appendOutputLine(
            `\n*** Build ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${rec.exit_summary}) — ${state.diagErrors} Error(s), ${state.diagWarnings} Warning(s) — Elapsed: ${sec}s ***`,
          );
          $("buildOutputStatus").textContent = rec.succeeded ? `OK (${sec}s)` : `ERR (${sec}s)`;
        }
        logEvent(`Build ${rec.succeeded ? "SUCCEEDED" : "FAILED"} (${sec}s)`, rec.succeeded ? "ok" : "error");
        applyBuildRecordResult(rec, buildMode, buildProjectKey, buildTargetName);
        if (activeCtx()) {
          refreshMemoryUsage();
        }
      } else {
        if (activeCtx()) {
          appendOutputLine(`\n*** Build ERROR: ${data.error?.message || "unknown"} ***`);
          $("buildOutputStatus").textContent = "Failed";
          clearStaleArtifactState("构建失败：已清除旧 ELF 引用");
        }
      }
    }
  };
  await pollJob();
  if (state.isBuilding) {
    state.buildJobTimer = window.setInterval(pollJob, 250);
  }
}
