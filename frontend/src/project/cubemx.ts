import { $, api, el, logEvent, normalizePathKey, state } from "../core/state";
import { getSavedIocBinding, setSavedIocBinding } from "../core/workspaceMemory";
import { checkExternalChanges, reloadTabFromDisk } from "../editor/externalSync";
import { openEditorFile, saveAllDirtyTabs } from "../editor/tabs";
import { isTabInBuildProject, requestBuild } from "./build";
import { indexCppProject, renderProjectTree } from "./project";

let lastStatus: any = null;
let activeSnapshotId: string | null = null;

function setStagePill(id: string, status: "idle" | "ok" | "err" | "warn", text: string): void {
  const pill = document.getElementById(id);
  if (!pill) return;
  pill.className = `cubemx-stage-pill is-${status}`;
  pill.textContent = text;
}

function setMsg(text: string, isError = false): void {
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

function renderIocSummary(summary: any): void {
  const box = document.getElementById("cubemxIocSummary");
  if (!box) return;
  box.replaceChildren();
  if (!summary) {
    box.appendChild(el("div", { class: "muted small", text: "未选择或无法解析 .ioc 文件。" }));
    return;
  }
  const metaRows = [
    ["MCU", `${summary.mcu_name || "unknown"}${summary.package ? ` (${summary.package})` : ""}`],
    ["CubeMX", summary.cube_version || "unknown"],
    ["FW Package", summary.firmware_package || "unknown"],
    ["Toolchain", summary.toolchain || "unknown"],
  ];
  for (const [k, v] of metaRows) {
    box.appendChild(el("div", { class: "small" }, [
      el("span", { class: "muted", text: `${k}: ` }),
      el("span", { class: "mono", text: v }),
    ]));
  }
  if (Array.isArray(summary.peripherals) && summary.peripherals.length > 0) {
    box.appendChild(el("div", { class: "small", style: "margin-top:4px;" }, [
      el("span", { class: "muted", text: "外设: " }),
      el("span", { class: "mono", text: summary.peripherals.join(", ") }),
    ]));
  }
  if (Array.isArray(summary.gpio_pins) && summary.gpio_pins.length > 0) {
    const pinText = summary.gpio_pins
      .slice(0, 12)
      .map((p: any) => `${p.pin}${p.label ? `(${p.label})` : ""}`)
      .join(", ");
    box.appendChild(el("div", { class: "small", style: "margin-top:2px;" }, [
      el("span", { class: "muted", text: `GPIO (${summary.gpio_pins.length}): ` }),
      el("span", { class: "mono", text: pinText + (summary.gpio_pins.length > 12 ? " …" : "") }),
    ]));
  }
}

function renderSnapshots(snapshots: any[]): void {
  const list = document.getElementById("cubemxSnapshotList");
  if (!list) return;
  list.replaceChildren();
  if (!Array.isArray(snapshots) || snapshots.length === 0) {
    list.appendChild(el("div", { class: "muted small", text: "暂无快照。打开 CubeMX 或生成前会自动创建可恢复副本（含未跟踪文件）。" }));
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
        el("span", { class: "muted small", text: `${ts} · ${s.file_count} 文件` }),
      ]),
      el("span", { class: "header-actions" }, [
        el("button", {
          type: "button",
          class: "btn btn-xs",
          text: "差异",
          onclick: () => {
            activeSnapshotId = s.snapshot_id;
            renderSnapshots(snapshots);
            void runCubeMxDiff(s.snapshot_id);
          },
        }),
        el("button", {
          type: "button",
          class: "btn btn-xs btn-danger",
          text: "恢复",
          onclick: () => void runCubeMxRestore(s.snapshot_id),
        }),
      ]),
    ]);
    list.appendChild(row);
  }
}

function renderDiff(diff: any): void {
  const box = document.getElementById("cubemxDiffBox");
  if (!box) return;
  box.replaceChildren();
  if (!diff) {
    box.hidden = true;
    return;
  }
  const added: any[] = diff.added || [];
  const modified: any[] = diff.modified || [];
  const deleted: any[] = diff.deleted || [];
  const hints: any[] = diff.init_hints || [];
  box.hidden = false;

  box.appendChild(el("div", { class: "small", style: "margin-bottom:4px;font-weight:600;" }, [
    el("span", { text: `变更清单 (+${added.length} / ~${modified.length} / -${deleted.length})` }),
  ]));
  if (added.length === 0 && modified.length === 0 && deleted.length === 0) {
    box.appendChild(el("div", { class: "muted small", text: "相对快照无文件变更。" }));
    return;
  }
  const addSection = (title: string, cls: string, items: any[], clickable: boolean) => {
    if (!items.length) return;
    box.appendChild(el("div", { class: `small ${cls}`, text: `${title} (${items.length}):` }));
    for (const it of items.slice(0, 40)) {
      if (clickable) {
        box.appendChild(el("button", {
          type: "button",
          class: "cubemx-diff-link mono small",
          text: it.rel_path,
          onclick: () => {
            ($("cubemxDialog") as HTMLDialogElement | null)?.close();
            void openEditorFile(it.abs_path, 1, null, true);
          },
        }));
      } else {
        box.appendChild(el("div", { class: "mono small muted", text: it.rel_path }));
      }
    }
  };
  addSection("新增", "sev-ok", added, true);
  addSection("修改", "sev-warning", modified, true);
  addSection("删除", "sev-error", deleted, false);

  if (hints.length > 0) {
    box.appendChild(el("div", { class: "small", style: "margin-top:6px;font-weight:600;", text: "定位生成代码 (GPIO / MX_*_Init):" }));
    for (const h of hints.slice(0, 15)) {
      box.appendChild(el("button", {
        type: "button",
        class: "cubemx-diff-link mono small",
        text: `${h.rel_path}:${h.line}  ${h.symbol}`,
        title: h.preview,
        onclick: () => {
          ($("cubemxDialog") as HTMLDialogElement | null)?.close();
          void openEditorFile(h.abs_path, h.line, null, true);
        },
      }));
    }
  }
}

function renderUnsavedWarning(): void {
  const box = document.getElementById("cubemxUnsavedBox");
  const projPath = state.project?.project_path || "";
  if (!box || !projPath) return;
  const dirtyTabs = state.openTabs.filter((t) => t.kind !== "scope" && t.dirty && isTabInBuildProject(t.path, projPath));
  if (dirtyTabs.length === 0) {
    box.hidden = true;
    return;
  }
  box.hidden = false;
  box.replaceChildren(
    el("span", { class: "small", text: `检测到 ${dirtyTabs.length} 个未保存文件，建议生成前先保存。` }),
    el("button", {
      type: "button",
      class: "btn btn-xs",
      text: "保存全部",
      onclick: async () => {
        await saveAllDirtyTabs((tab) => isTabInBuildProject(tab.path, projPath));
        renderUnsavedWarning();
      },
    }),
  );
}

function renderToolStatus(data: any): void {
  const box = document.getElementById("cubemxToolStatus");
  if (!box) return;
  box.replaceChildren();
  const tool = data?.cubemx_tool;
  if (tool?.found) {
    box.appendChild(el("div", { class: "small" }, [
      el("span", { class: "sev-ok", text: "● STM32CubeMX: " }),
      el("span", { class: "mono", text: tool.path || "" }),
    ]));
    box.appendChild(el("div", { class: "muted small", text: tool.note || "" }));
  } else {
    box.appendChild(el("div", { class: "small sev-warning", text: "○ 未检测到本机 STM32CubeMX，仍可正常打开和构建已有源码。" }));
  }
  if (data?.is_csolution) {
    const ct = data.csolution_tools || {};
    const statusParts = [
      `csolution=${ct.csolution ? "OK" : "MISSING"}`,
      `cbuild=${ct.cbuild ? "OK" : "MISSING"}`,
      `cbridge=${ct.cbridge ? "OK" : "MISSING"}`,
    ];
    box.appendChild(el("div", { class: "small mono muted", style: "margin-top:4px;", text: `CMSIS-Toolbox: ${statusParts.join(" · ")}` }));
    const mp: any[] = state.project?.missing_packs || [];
    if (mp.length > 0) {
      box.appendChild(el("div", {
        class: "small sev-error",
        style: "margin-top:2px;",
        text: `缺失 Pack: ${mp.map((p) => `${p.vendor}::${p.name}${p.version ? `@${p.version}` : ""}`).join(", ")}`,
      }));
    }
  }
}

async function refreshCubeMxStatus(): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath) return;
  const target = state.activeTarget?.name || undefined;
  const boundIoc = getSavedIocBinding(projPath, target);
  const exeInput = document.getElementById("cubemxExeInput") as HTMLInputElement | null;
  const { json } = await api("/api/project/cubemx/status", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target,
      bound_ioc: boundIoc || undefined,
      cubemx_path: exeInput?.value.trim() || undefined,
    }),
  });
  if (!json.ok) {
    setMsg(`获取 CubeMX 状态失败: ${json.error?.message || "unknown"}`, true);
    return;
  }
  lastStatus = json.data;
  const sel = document.getElementById("cubemxIocSelect") as HTMLSelectElement | null;
  if (sel) {
    sel.replaceChildren();
    const list: string[] = [...(json.data.ioc_candidates || [])];
    if (json.data.selected_ioc && !list.some((p) => normalizePathKey(p) === normalizePathKey(json.data.selected_ioc))) {
      list.unshift(json.data.selected_ioc);
    }
    if (list.length === 0) {
      sel.appendChild(el("option", { value: "", text: "(未发现 .ioc 文件，可点击浏览)" }));
    } else {
      for (const p of list) {
        const name = p.split(/[\\/]/).pop() || p;
        sel.appendChild(el("option", { value: p, text: name, title: p }));
      }
      if (json.data.selected_ioc) sel.value = json.data.selected_ioc;
    }
  }
  const genBtn = document.getElementById("cubemxCsolutionGenBtn") as HTMLButtonElement | null;
  if (genBtn) genBtn.hidden = !json.data.is_csolution;
  renderToolStatus(json.data);
  renderIocSummary(json.data.ioc_summary);
  renderSnapshots(json.data.snapshots || []);
  renderUnsavedWarning();
}

function selectedIocPath(): string {
  const sel = document.getElementById("cubemxIocSelect") as HTMLSelectElement | null;
  return sel?.value.trim() || "";
}

function autoSnapshotEnabled(): boolean {
  const chk = document.getElementById("cubemxAutoSnapChk") as HTMLInputElement | null;
  return chk ? chk.checked : true;
}

function applyRefreshedProject(project: any): void {
  if (!project) return;
  const curName = state.activeTarget?.name;
  state.project = project;
  state.activeTarget = (project.targets || []).find((t: any) => t.name === curName) || project.targets?.[0] || null;
  renderProjectTree();
  indexCppProject(true);
}

async function runCubeMxOpen(mode: "gui" | "csolution_generator"): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath) return;
  const iocPath = selectedIocPath();
  if (mode === "gui" && !iocPath) {
    setMsg("请先选择或浏览一个 .ioc 文件。", true);
    return;
  }
  const exeInput = document.getElementById("cubemxExeInput") as HTMLInputElement | null;
  setMsg(mode === "gui" ? "正在创建快照并启动 STM32CubeMX…" : "正在运行 csolution run -g CubeMX…");
  const { json } = await api("/api/project/cubemx/open", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target: state.activeTarget?.name || undefined,
      ioc_path: iocPath || undefined,
      cubemx_path: exeInput?.value.trim() || undefined,
      create_snapshot: autoSnapshotEnabled(),
      mode,
    }),
  });
  if (!json.ok) {
    setMsg(json.error?.message || "启动失败", true);
    return;
  }
  if (json.data?.snapshot?.snapshot_id) {
    activeSnapshotId = json.data.snapshot.snapshot_id;
  }
  if (mode === "csolution_generator") {
    const gr = json.data?.generator_result;
    setStagePill("cubemxStageGen", gr?.succeeded ? "ok" : "err", gr?.succeeded ? "生成: 完成" : "生成: 失败");
    setMsg(gr?.log?.slice(0, 400) || (gr?.succeeded ? "CubeMX Generator 执行完成。" : "CubeMX Generator 失败。"), !gr?.succeeded);
  } else {
    setMsg(`已启动 STM32CubeMX (PID ${json.data?.pid ?? "?"})。保存生成后点击“检查变更并刷新工程”。`);
    logEvent(`Launched STM32CubeMX for ${iocPath} (PID ${json.data?.pid ?? "?"})`, "ok");
  }
  await refreshCubeMxStatus();
}

async function runCubeMxGenerate(mode: "cli" | "csolution_generator"): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath) return;
  const iocPath = selectedIocPath();
  if (mode === "cli" && !iocPath) {
    setMsg("请先选择或浏览一个 .ioc 文件。", true);
    return;
  }
  const exeInput = document.getElementById("cubemxExeInput") as HTMLInputElement | null;
  setStagePill("cubemxStageGen", "warn", "生成: 进行中");
  setStagePill("cubemxStageImport", "idle", "导入: 等待");
  setStagePill("cubemxStageBuild", "idle", "编译: 等待");
  setMsg("正在备份快照并执行代码生成…");
  const { json } = await api("/api/project/cubemx/generate", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      target: state.activeTarget?.name || undefined,
      ioc_path: iocPath || undefined,
      cubemx_path: exeInput?.value.trim() || undefined,
      create_snapshot: autoSnapshotEnabled(),
      mode,
    }),
  });
  if (!json.ok) {
    setStagePill("cubemxStageGen", "err", "生成: 失败");
    setMsg(json.error?.message || "代码生成失败", true);
    return;
  }
  const d = json.data || {};
  if (d.snapshot?.snapshot_id) activeSnapshotId = d.snapshot.snapshot_id;
  setStagePill("cubemxStageGen", d.generate?.ok ? "ok" : "err", d.generate?.ok ? "生成: 成功" : "生成: 失败");
  setStagePill("cubemxStageImport", d.import?.ok ? "ok" : "err", d.import?.ok ? "导入: 成功" : "导入: 失败");
  if (d.import?.project) applyRefreshedProject(d.import.project);
  if (d.diff) renderDiff(d.diff);
  void checkExternalChanges();
  setMsg(
    d.generate?.ok
      ? `${d.generate.summary || "生成完成"}。可点击“原构建链编译验证”。`
      : `生成失败: ${d.generate?.summary || "请检查日志"}${d.generate?.log ? `\n${d.generate.log.slice(0, 300)}` : ""}`,
    !d.generate?.ok,
  );
  await refreshCubeMxStatus();
}

async function runCubeMxDiff(snapshotId?: string): Promise<void> {
  const projPath = state.project?.project_path;
  const sid = snapshotId || activeSnapshotId;
  if (!projPath || !sid) {
    setMsg("暂无可比较的快照。", true);
    return;
  }
  const { json } = await api("/api/project/cubemx/diff", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      snapshot_id: sid,
      target: state.activeTarget?.name || undefined,
    }),
  });
  if (!json.ok) {
    setMsg(`差异检查失败: ${json.error?.message || "unknown"}`, true);
    return;
  }
  renderDiff(json.data?.diff);
  if (json.data?.project) {
    applyRefreshedProject(json.data.project);
    setStagePill("cubemxStageImport", "ok", "导入: 已刷新");
  }
  void checkExternalChanges();
  setMsg("已刷新工程树、C/C++ 索引并检测外部变更。");
}

async function runCubeMxRestore(snapshotId: string): Promise<void> {
  const projPath = state.project?.project_path;
  if (!projPath) return;
  if (!window.confirm(`确定恢复到快照 ${snapshotId}？\n将还原已修改/删除的文件（含未跟踪文件），并删除快照后新增的文件。`)) {
    return;
  }
  const { json } = await api("/api/project/cubemx/restore", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath,
      snapshot_id: snapshotId,
      target: state.activeTarget?.name || undefined,
    }),
  });
  if (!json.ok) {
    setMsg(`恢复快照失败: ${json.error?.message || "unknown"}`, true);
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
  setMsg(`已恢复 ${rep?.restored_count ?? 0} 个文件，移除 ${rep?.removed_added_count ?? 0} 个新增文件。`);
  logEvent(`Restored CubeMX snapshot ${snapshotId}`, "ok");
  await refreshCubeMxStatus();
}

export async function openCubeMxDialog(): Promise<void> {
  if (!state.project?.project_path) {
    logEvent("请先打开一个工程。", "error");
    return;
  }
  setMsg("");
  setStagePill("cubemxStageGen", "idle", "生成: —");
  setStagePill("cubemxStageImport", "idle", "导入: —");
  setStagePill("cubemxStageBuild", "idle", "编译: —");
  const diffBox = document.getElementById("cubemxDiffBox");
  if (diffBox) diffBox.hidden = true;
  ($("cubemxDialog") as HTMLDialogElement | null)?.showModal();
  await refreshCubeMxStatus();
}

export function initCubeMxEvents(): void {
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
        initial_dir: lastStatus?.project_root || state.project?.base_dir || undefined,
      }),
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
    ($("cubemxDialog") as HTMLDialogElement | null)?.close();
    void requestBuild(false, "build");
  });
  document.getElementById("cubemxRefreshBtn")?.addEventListener("click", () => void refreshCubeMxStatus());
  document.getElementById("cubemxCloseBtn")?.addEventListener("click", () => {
    ($("cubemxDialog") as HTMLDialogElement | null)?.close();
  });
}
