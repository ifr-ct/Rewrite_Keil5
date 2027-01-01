import { $, api, el, fmtBytes, logEvent, state } from "../core/state";
import { markProjectConfigSaved, markTabSaving, unmarkTabSaving } from "../editor/externalSync";
import { openFolderSetupDialog } from "./folderSetup";
import { renderProjectTree } from "./project";

interface FileOptionsState {
  projectPath: string;
  targetName: string;
  groupName: string;
  oldFilePath: string;
  useAc6: boolean;
  initial: any;
}

let activeCtx: FileOptionsState | null = null;

function triLabel(val: number): string {
  if (val === 1) return "启用";
  if (val === 0) return "禁用";
  return "默认";
}

function setTriState(id: string, rawVal: number | undefined, fallback: 0 | 1 | 2 = 2): void {
  const chk = document.getElementById(id) as HTMLInputElement | null;
  if (!chk) return;
  const v = rawVal === 0 || rawVal === 1 || rawVal === 2 ? rawVal : fallback;
  chk.dataset.tristate = String(v);
  chk.checked = v === 1;
  chk.indeterminate = v === 2;
  const label = chk.closest("label");
  const tag = label?.querySelector(".fopt-tri-tag");
  if (tag) tag.textContent = triLabel(v);
  chk.title = `当前：${triLabel(v)}（点击在 默认 / 启用 / 禁用 间切换）`;
}

function getTriState(id: string, fallback: 0 | 1 | 2 = 2): 0 | 1 | 2 {
  const chk = document.getElementById(id) as HTMLInputElement | null;
  if (!chk) return fallback;
  const v = Number(chk.dataset.tristate);
  return v === 0 || v === 1 || v === 2 ? v : fallback;
}

const PROP_TRI_IDS: Array<[string, string, 0 | 1 | 2]> = [
  ["fopt_include_build", "include_in_build", 2],
  ["fopt_always_build", "always_build", 2],
  ["fopt_gen_asm", "generate_assembly_file", 2],
  ["fopt_asm_src", "assemble_assembly_file", 2],
  ["fopt_compr_img", "compr_img", 1],
];

const CCPP_TRI_IDS: Array<[string, string]> = [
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
  ["fopt_c_xo", "execute_only"],
];

function fillRegionSelect(selectId: string, regions: Array<{ value: number; label: string }>, selectedVal: number): void {
  const sel = $(selectId) as HTMLSelectElement | null;
  if (!sel) return;
  sel.replaceChildren(el("option", { value: "0", text: "<default>" }));
  for (const r of regions || []) {
    sel.appendChild(el("option", { value: String(r.value), text: r.label }));
  }
  sel.value = String(selectedVal ?? 0);
}

function syncComprImgEnabled(): void {
  const ft = ($("fopt_file_type") as HTMLSelectElement | null)?.value;
  const chk = $("fopt_compr_img") as HTMLInputElement | null;
  if (chk) chk.disabled = ft !== "9";
}

function updateFileCCppPreview(): void {
  const pre = $("fopt_c_preview");
  if (!pre) return;
  const flags: string[] = [];
  const optim = Number(($("fopt_c_optim") as HTMLSelectElement).value);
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
  const defs = ($("fopt_c_defines") as HTMLInputElement).value.split(/[,;\s]+/).filter(Boolean);
  for (const d of defs) flags.push(`-D${d}`);
  const undefs = ($("fopt_c_undefines") as HTMLInputElement).value.split(/[,;\s]+/).filter(Boolean);
  for (const u of undefs) flags.push(`-U${u}`);
  const incs = ($("fopt_c_includes") as HTMLTextAreaElement).value.split(";").map((s) => s.trim()).filter(Boolean);
  for (const inc of incs) flags.push(`-I${inc}`);
  const misc = ($("fopt_c_misc") as HTMLInputElement).value.trim();
  if (misc) flags.push(misc);
  pre.textContent = flags.filter(Boolean).join(" ") || "(继承 Target 设置)";
}

function fillFileOptionsForm(opts: any, useAc6: boolean, romRegions: any[], ramRegions: any[]): void {
  $("file-options-title").textContent = `Options for File '${opts.file_name || opts.file_path}'`;
  $("foptGroupBadge").textContent = `Group: ${opts.group_name}`;
  ($("fopt_path") as HTMLInputElement).value = opts.file_path || "";
  ($("fopt_file_type") as HTMLSelectElement).value = String(opts.file_type || "1");
  ($("fopt_size") as HTMLInputElement).value = opts.exists_on_disk && opts.size_bytes != null
    ? `${opts.size_bytes} Bytes (${fmtBytes(opts.size_bytes)})`
    : "文件不存在";
  ($("fopt_mtime") as HTMLInputElement).value = opts.exists_on_disk && opts.last_modified_ms != null
    ? new Date(opts.last_modified_ms).toLocaleString()
    : "—";
  ($("fopt_stop_exit") as HTMLSelectElement).value = String(opts.properties?.stop_on_exit_code ?? 11);
  ($("fopt_custom_arg") as HTMLInputElement).value = opts.properties?.custom_argument || "";

  for (const [id, key, fb] of PROP_TRI_IDS) {
    setTriState(id, opts.properties?.[key], fb);
  }
  syncComprImgEnabled();

  fillRegionSelect("fopt_mem_code", romRegions, opts.properties?.code_const_region ?? 0);
  fillRegionSelect("fopt_mem_zi", ramRegions, opts.properties?.zi_region ?? 0);
  fillRegionSelect("fopt_mem_other", ramRegions, opts.properties?.other_data_region ?? 0);

  const c = opts.c_cpp || {};
  ($("fopt_c_defines") as HTMLInputElement).value = c.defines || "";
  ($("fopt_c_undefines") as HTMLInputElement).value = c.undefines || "";
  ($("fopt_c_optim") as HTMLSelectElement).value = String(c.optim ?? 0);
  ($("fopt_c_warnings") as HTMLSelectElement).value = String(c.warnings ?? 0);
  ($("fopt_c_v6lang") as HTMLSelectElement).value = String(c.ac6_c_lang ?? 0);
  ($("fopt_c_v6langp") as HTMLSelectElement).value = String(c.ac6_cpp_lang ?? 0);
  const ac6Row = document.getElementById("foptAc6LangRow");
  if (ac6Row) ac6Row.hidden = !useAc6 && !c.ac6_c_lang && !c.ac6_cpp_lang;

  for (const [id, key] of CCPP_TRI_IDS) {
    setTriState(id, c[key], 2);
  }
  ($("fopt_c_includes") as HTMLTextAreaElement).value = c.include_paths || "";
  ($("fopt_c_misc") as HTMLInputElement).value = c.misc_controls || "";
  $("foptStatusMsg").textContent = "";
  updateFileCCppPreview();
}

function readFileOptionsForm(): any {
  const base = activeCtx?.initial || {};
  const properties: any = {
    ...(base.properties || {}),
    stop_on_exit_code: Number(($("fopt_stop_exit") as HTMLSelectElement).value),
    custom_argument: ($("fopt_custom_arg") as HTMLInputElement).value,
    code_const_region: Number(($("fopt_mem_code") as HTMLSelectElement).value) || 0,
    zi_region: Number(($("fopt_mem_zi") as HTMLSelectElement).value) || 0,
    other_data_region: Number(($("fopt_mem_other") as HTMLSelectElement).value) || 0,
  };
  for (const [id, key, fb] of PROP_TRI_IDS) {
    properties[key] = getTriState(id, fb);
  }
  const c_cpp: any = {
    ...(base.c_cpp || {}),
    optim: Number(($("fopt_c_optim") as HTMLSelectElement).value) || 0,
    warnings: Number(($("fopt_c_warnings") as HTMLSelectElement).value) || 0,
    ac6_c_lang: Number(($("fopt_c_v6lang") as HTMLSelectElement).value) || 0,
    ac6_cpp_lang: Number(($("fopt_c_v6langp") as HTMLSelectElement).value) || 0,
    defines: ($("fopt_c_defines") as HTMLInputElement).value,
    undefines: ($("fopt_c_undefines") as HTMLInputElement).value,
    include_paths: ($("fopt_c_includes") as HTMLTextAreaElement).value,
    misc_controls: ($("fopt_c_misc") as HTMLInputElement).value,
  };
  for (const [id, key] of CCPP_TRI_IDS) {
    c_cpp[key] = getTriState(id, 2);
  }
  return {
    ...base,
    file_path: ($("fopt_path") as HTMLInputElement).value.trim(),
    file_type: ($("fopt_file_type") as HTMLSelectElement).value,
    properties,
    c_cpp,
  };
}

export async function openFileOptionsDialog(f: { group: string; path: string; resolved_path: string }): Promise<void> {
  if (!state.project?.project_path || !state.activeTarget) {
    logEvent("请先打开 Keil .uvprojx 工程。", "error");
    return;
  }
  const { json } = await api("/api/project/file-options/load", {
    method: "POST",
    body: JSON.stringify({
      project_path: state.project.project_path,
      target: state.activeTarget.name,
      group_name: f.group,
      file_path: f.resolved_path || f.path,
    }),
  });
  if (!json.ok || !json.data?.options) {
    logEvent(`加载文件编译选项失败: ${json.error?.message || "error"}`, "error");
    return;
  }
  activeCtx = {
    projectPath: state.project.project_path,
    targetName: state.activeTarget.name,
    groupName: f.group,
    oldFilePath: json.data.options.file_path || f.path,
    useAc6: Boolean(json.data.use_ac6),
    initial: json.data.options,
  };
  fillFileOptionsForm(
    json.data.options,
    Boolean(json.data.use_ac6),
    json.data.rom_regions || [],
    json.data.ram_regions || [],
  );
  // Activate Properties tab inside the modal
  ($("fopt-tab-props") as HTMLElement | null)?.click();
  ($("fileOptionsDialog") as HTMLDialogElement).showModal();
}

async function saveFileOptions(): Promise<void> {
  if (!activeCtx) return;
  const updated = readFileOptionsForm();
  $("foptStatusMsg").textContent = "保存中…";
  markTabSaving(activeCtx.projectPath);
  try {
    const { json } = await api("/api/project/file-options/save", {
      method: "POST",
      body: JSON.stringify({
        project_path: activeCtx.projectPath,
        target: activeCtx.targetName,
        group_name: activeCtx.groupName,
        old_file_path: activeCtx.oldFilePath,
        options: updated,
      }),
    });
    if (!json.ok) {
      $("foptStatusMsg").textContent = `保存失败: ${json.error?.message || "error"}`;
      return;
    }
    markProjectConfigSaved();
    if (json.data?.project) {
      state.project = json.data.project;
      state.activeTarget = (state.project.targets || []).find((t: any) => t.name === activeCtx!.targetName)
        || state.project.targets?.[0]
        || null;
      renderProjectTree();
    }
    ($("fileOptionsDialog") as HTMLDialogElement).close();
    logEvent(`已保存文件编译选项: ${updated.file_name || updated.file_path}`, "ok");
  } finally {
    unmarkTabSaving(activeCtx.projectPath);
  }
}

function resetFileOptionsToDefaults(): void {
  if (!activeCtx) return;
  ($("fopt_stop_exit") as HTMLSelectElement).value = "11";
  ($("fopt_custom_arg") as HTMLInputElement).value = "";
  ($("fopt_mem_code") as HTMLSelectElement).value = "0";
  ($("fopt_mem_zi") as HTMLSelectElement).value = "0";
  ($("fopt_mem_other") as HTMLSelectElement).value = "0";
  for (const [id, , fb] of PROP_TRI_IDS) {
    setTriState(id, fb, fb);
  }
  ($("fopt_c_defines") as HTMLInputElement).value = "";
  ($("fopt_c_undefines") as HTMLInputElement).value = "";
  ($("fopt_c_optim") as HTMLSelectElement).value = "0";
  ($("fopt_c_warnings") as HTMLSelectElement).value = "0";
  ($("fopt_c_v6lang") as HTMLSelectElement).value = "0";
  ($("fopt_c_v6langp") as HTMLSelectElement).value = "0";
  for (const [id] of CCPP_TRI_IDS) {
    setTriState(id, 2, 2);
  }
  ($("fopt_c_includes") as HTMLTextAreaElement).value = "";
  ($("fopt_c_misc") as HTMLInputElement).value = "";
  $("foptStatusMsg").textContent = "已重置为继承 Target 默认值（点击 OK 保存生效）。";
  updateFileCCppPreview();
}

export function initFileOptionsEvents(): void {
  const dlg = $("fileOptionsDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  $("foptCancelBtn").addEventListener("click", () => dlg.close());
  $("foptOkBtn").addEventListener("click", () => { void saveFileOptions(); });
  $("foptDefaultsBtn").addEventListener("click", resetFileOptionsToDefaults);
  $("fopt_file_type").addEventListener("change", syncComprImgEnabled);
  $("fopt_c_includes_btn")?.addEventListener("click", () => {
    openFolderSetupDialog({
      inputId: "fopt_c_includes",
      subtitle: "Setup File Compiler Include Paths:",
      onApply: updateFileCCppPreview,
    });
  });

  for (const [id] of [...PROP_TRI_IDS.map(([i]) => [i]), ...CCPP_TRI_IDS.map(([i]) => [i])]) {
    const chk = document.getElementById(id) as HTMLInputElement | null;
    if (!chk) continue;
    chk.addEventListener("click", (e) => {
      e.preventDefault();
      const cur = getTriState(id);
      const next: 0 | 1 | 2 = cur === 2 ? 1 : cur === 1 ? 0 : 2;
      setTriState(id, next);
      updateFileCCppPreview();
    });
  }

  for (const id of [
    "fopt_c_defines", "fopt_c_undefines", "fopt_c_optim", "fopt_c_warnings",
    "fopt_c_v6lang", "fopt_c_v6langp", "fopt_c_includes", "fopt_c_misc",
  ]) {
    const node = document.getElementById(id);
    if (node) {
      node.addEventListener("input", updateFileCCppPreview);
      node.addEventListener("change", updateFileCCppPreview);
    }
  }
}
