import { $, api, el, logEvent, state } from "../core/state";
import { openEditorFile } from "../editor/tabs";
import { inspectProject } from "./project";

let currentStep = 1;
let lastPreview: any = null;

function setStep(step: number): void {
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

export function openMigrateWizard(): void {
  const projPath = state.project?.project_path || "";
  if (!projPath || !projPath.toLowerCase().endsWith(".uvprojx")) {
    logEvent("请先打开一个 Keil .uvprojx 工程再运行导出向导。", "error");
    return;
  }
  const dlg = $("migrateDialog") as HTMLDialogElement | null;
  if (!dlg) return;

  ($("migSourceInput") as HTMLInputElement).value = projPath;
  const tSel = $("migTargetSelect") as HTMLSelectElement;
  tSel.replaceChildren();
  for (const t of state.project.targets || []) {
    const opt = el("option", { value: t.name, text: t.name }) as HTMLOptionElement;
    if (state.activeTarget?.name === t.name) opt.selected = true;
    tSel.appendChild(opt);
  }

  const baseDir = (state.project.base_dir || "").replace(/[\\/]+$/, "");
  const defaultOut = baseDir ? `${baseDir}\\cmake_export` : "";
  ($("migOutDirInput") as HTMLInputElement).value = defaultOut;
  $("migStatus").textContent = "";
  lastPreview = null;
  setStep(1);
  dlg.showModal();
}

function readMigrateOptions() {
  return {
    generator: ($("migGeneratorSelect") as HTMLSelectElement).value || "Ninja",
    emit_arm_gcc_flags: ($("migArmFlagsChk") as HTMLInputElement).checked,
    overwrite: ($("migOverwriteChk") as HTMLInputElement).checked,
  };
}

async function runPreview(): Promise<void> {
  const uvprojx_path = ($("migSourceInput") as HTMLInputElement).value.trim();
  const target = ($("migTargetSelect") as HTMLSelectElement).value || undefined;
  const out_dir = ($("migOutDirInput") as HTMLInputElement).value.trim();
  if (!out_dir) {
    $("migStatus").textContent = "请填写输出目录。";
    return;
  }
  $("migStatus").textContent = "正在分析并生成预览…";
  const { json } = await api("/api/project/migrate/preview", {
    method: "POST",
    body: JSON.stringify({ uvprojx_path, target, out_dir, options: readMigrateOptions() }),
  });
  if (!json.ok) {
    $("migStatus").textContent = `预览失败: ${json.error?.message || "error"}`;
    return;
  }
  lastPreview = json.data;
  const rep = lastPreview.report;
  const exist: string[] = lastPreview.existing_files || [];
  $("migPreviewSummary").replaceChildren(
    el("span", { class: "migrate-badge-ok", text: `自动映射: ${rep.auto_mapped.length}` }),
    " · ",
    el("span", { class: "migrate-badge-warn", text: `需人工复核: ${rep.manual_review.length}` }),
    " · ",
    el("span", { class: "migrate-badge-err", text: `阻塞项: ${rep.blocking.length}` }),
    exist.length ? el("div", { class: "sev-error", text: `输出目录已存在: ${exist.join(", ")}` }) : null,
  );
  $("migPreviewCmake").textContent = lastPreview.cmake_lists || "";
  $("migPreviewPresets").textContent = lastPreview.cmake_presets || "";

  const issues = $("migIssuesList");
  issues.replaceChildren();
  for (const b of rep.blocking || []) {
    issues.appendChild(el("div", { class: "seg-item small" }, [
      el("span", { class: "migrate-badge-err", text: "[阻塞] " }),
      el("strong", { class: "mono", text: b.item }),
      el("div", { class: "muted", text: b.detail }),
    ]));
  }
  for (const m of rep.manual_review || []) {
    issues.appendChild(el("div", { class: "seg-item small" }, [
      el("span", { class: "migrate-badge-warn", text: "[复核] " }),
      el("strong", { class: "mono", text: m.item }),
      el("div", { class: "muted", text: m.detail }),
    ]));
  }
  $("migStatus").textContent = "预览完成（尚未写入磁盘）。";
  setStep(2);
}

async function runExport(): Promise<void> {
  const uvprojx_path = ($("migSourceInput") as HTMLInputElement).value.trim();
  const target = ($("migTargetSelect") as HTMLSelectElement).value || undefined;
  const out_dir = ($("migOutDirInput") as HTMLInputElement).value.trim();
  $("migStatus").textContent = "正在导出 CMake 工程…";
  const { json } = await api("/api/project/migrate", {
    method: "POST",
    body: JSON.stringify({ uvprojx_path, target, out_dir, options: readMigrateOptions() }),
  });
  if (!json.ok) {
    $("migStatus").textContent = `导出失败: ${json.error?.message || "error"}`;
    logEvent(`Migrate failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  lastPreview = json.data;
  const rep = lastPreview.report;
  $("migResultSummary").replaceChildren(
    el("strong", { text: rep.succeeded ? "导出成功 (READY)" : `已导出脚手架（存在 ${rep.blocking.length} 个阻塞项，需人工处理）` }),
    el("div", { class: "mono muted", text: rep.out_dir }),
  );
  const cl = $("migChecklist");
  cl.replaceChildren();
  for (const item of rep.verification_checklist || []) {
    cl.appendChild(el("div", { class: "seg-item small", text: `☐ ${item}` }));
  }
  $("migStatus").textContent = "已写入 CMakeLists.txt、CMakePresets.json、migration_report.{json,md}。";
  logEvent(`Exported CMake scaffold to ${rep.out_dir}`, "ok");
  setStep(3);
}

export function initMigrateEvents(): void {
  $("openMigrateBtn")?.addEventListener("click", openMigrateWizard);
  $("migBackBtn")?.addEventListener("click", () => setStep(1));
  $("migNextBtn")?.addEventListener("click", runPreview);
  $("migExportBtn")?.addEventListener("click", runExport);
  $("migCloseBtn")?.addEventListener("click", () => ($("migrateDialog") as HTMLDialogElement).close());
  $("migOpenCmakeBtn")?.addEventListener("click", async () => {
    const outDir = lastPreview?.report?.out_dir;
    if (!outDir) return;
    ($("migrateDialog") as HTMLDialogElement).close();
    await inspectProject(outDir);
  });
  $("migOpenReportBtn")?.addEventListener("click", async () => {
    const outDir = lastPreview?.report?.out_dir;
    if (!outDir) return;
    ($("migrateDialog") as HTMLDialogElement).close();
    await openEditorFile(`${outDir}\\migration_report.md`, 1, null, true);
  });
}
