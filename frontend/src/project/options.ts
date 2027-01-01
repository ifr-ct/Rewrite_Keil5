import { $, activateTab, api, appendOutputLine, el, logEvent, openOutputPanel, resolveEffectiveRunConfig, saveRunConfig, state, tsNow } from "../core/state";
import { syncDebugModeUi } from "../core/shell";
import { openDriverSetup, refreshProbeDropdowns, syncDebuggerPresetSelect } from "./driverSetup";
import { refreshMemoryUsage, renderPacks, renderProjectTree } from "./project";
import { markProjectConfigSaved, markTabSaving, unmarkTabSaving } from "../editor/externalSync";
import { openFolderSetupDialog } from "./folderSetup";
import { scheduleSaveWorkspaceMemory } from "../core/workspaceMemory";

function fillStudioRunConfigInputs(): void {
  const eff = resolveEffectiveRunConfig();
  const cfg = state.runConfig;
  const probeSel = $("opt_live_probe") as HTMLSelectElement | null;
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
  const beSel = $("opt_fl_backend") as HTMLSelectElement | null;
  if (beSel) {
    const uv4Opt = beSel.querySelector('option[value="uv4"]') as HTMLOptionElement | null;
    if (uv4Opt) uv4Opt.disabled = !isUvprojx;
    beSel.value = (isUvprojx && cfg.flash_backend === "uv4") ? "uv4" : "probe_rs";
  }
  const clkSel = $("opt_fl_clock") as HTMLSelectElement | null;
  if (clkSel) {
    const desired = String(eff.flash_clock_khz || 5000);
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

function readStudioRunConfigInputs(): void {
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
    flash_clock_khz: Number($("opt_fl_clock")?.value) || 5000,
    flash_erase_mode: $("opt_fl_erase_mode")?.value || "erase_sectors",
    flash_preverify: Boolean($("opt_fl_preverify")?.checked),
    flash_verify: Boolean($("opt_fl_verify")?.checked),
    flash_reset_and_run: Boolean($("opt_fl_reset")?.checked),
    flash_flm: $("opt_fl_flm")?.value.trim() || "",
    flash_dbgconf: $("opt_fl_dbgconf")?.value.trim() || "",
    flash_dbgconf_stop: Boolean($("opt_fl_dbgconf_stop")?.checked),
  };
  saveRunConfig();
  scheduleSaveWorkspaceMemory();
  syncDebugModeUi();
}

export function renderMemRows(tbodyId: string, areas: any[], isRam: boolean, selectedSlot: number): void {
  const tbody = $(tbodyId);
  tbody.replaceChildren();
  areas.forEach((slot: any, idx: number) => {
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
      lastCell,
    ]));
  });
}

export function updateControlPreviews(): void {
  const useAc6 = $("opt_use_ac6").value === "1";
  const cFlags: string[] = [];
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
  const incs = $("opt_c_includes").value.split(";").map((s: string) => s.trim()).filter(Boolean);
  for (const inc of incs) cFlags.push(`-I${inc}`);
  if ($("opt_c_misc").value.trim()) cFlags.push($("opt_c_misc").value.trim());
  $("opt_c_preview").textContent = cFlags.filter(Boolean).join(" ");

  const aFlags: string[] = [];
  if ($("opt_a_thumb").checked) aFlags.push("--thumb");
  if ($("opt_a_interw").checked) aFlags.push("--apcs=interwork");
  if ($("opt_a_defines").value.trim()) aFlags.push(`--pd "${$("opt_a_defines").value.trim()}"`);
  if ($("opt_a_misc").value.trim()) aFlags.push($("opt_a_misc").value.trim());
  $("opt_a_preview").textContent = aFlags.join(" ") || "(default)";

  const lFlags: string[] = [];
  if ($("opt_l_umf").checked) lFlags.push("--scatter <auto from Target dialog>");
  else if ($("opt_l_scatter").value.trim()) lFlags.push(`--scatter "${$("opt_l_scatter").value.trim()}"`);
  if ($("opt_l_ro_base").value.trim()) lFlags.push(`--ro-base ${$("opt_l_ro_base").value.trim()}`);
  if ($("opt_l_rw_base").value.trim()) lFlags.push(`--rw-base ${$("opt_l_rw_base").value.trim()}`);
  if ($("opt_l_repfail").checked) lFlags.push("--strict");
  if ($("opt_l_disabled_warn").value.trim()) lFlags.push(`--diag_suppress=${$("opt_l_disabled_warn").value.trim()}`);
  if ($("opt_l_misc").value.trim()) lFlags.push($("opt_l_misc").value.trim());
  $("opt_l_preview").textContent = lFlags.join(" ") || "(default)";
}

export function fillOptionsForm(o: any): void {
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

  const setPhase = (pfx: string, p: any) => {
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

export function readOptionsForm(): any {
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

  const romRows = Array.from($("optRomTableBody").querySelectorAll("tr")) as HTMLElement[];
  romRows.forEach((tr, i) => {
    const inputs = tr.querySelectorAll("input");
    o.target.rom_areas[i].enabled = inputs[0].checked;
    o.target.rom_areas[i].start = inputs[1].value.trim();
    o.target.rom_areas[i].size = inputs[2].value.trim();
    if (inputs[3]?.checked) o.target.rom_startup_slot = i;
  });
  const ramRows = Array.from($("optRamTableBody").querySelectorAll("tr")) as HTMLElement[];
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

  const getPhase = (pfx: string) => ({
    run1: $(`opt_${pfx}_run1`).checked,
    prog1: $(`opt_${pfx}_prog1`).value.trim(),
    dos16_1: $(`opt_${pfx}_dos1`).checked,
    stop1: $(`opt_${pfx}_stop1`).checked,
    run2: $(`opt_${pfx}_run2`).checked,
    prog2: $(`opt_${pfx}_prog2`).value.trim(),
    dos16_2: $(`opt_${pfx}_dos2`).checked,
    stop2: $(`opt_${pfx}_stop2`).checked,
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

export async function openTargetOptions(initialTabId = "opt-tab-target"): Promise<void> {
  await refreshProbeDropdowns();
  const path = state.project?.project_path;
  if (!path || !path.toLowerCase().endsWith(".uvprojx")) {
    $("target-options-title").textContent = "Options for Target (Debug & Download)";
    $("optProjectPath").textContent = "(无 .uvprojx)";
    $("optStatusMsg").textContent = "当前未打开 Keil 工程，仅保存调试与下载配置。";
    fillStudioRunConfigInputs();
    const tab = initialTabId === "opt-tab-target" ? "opt-tab-debug" : initialTabId;
    activateTab(tab);
    ($("targetOptionsDialog") as HTMLDialogElement).showModal();
    return;
  }
  const target = state.activeTarget?.name || $("targetSelect").value || undefined;
  const { json } = await api("/api/project/options/get", {
    method: "POST",
    body: JSON.stringify({ path, target }),
  });
  if (!json.ok) {
    logEvent(`Cannot load Target Options: ${json.error?.message || "error"}`, "error");
    openOutputPanel();
    appendOutputLine(`[${tsNow()}] *** Options load failed: ${json.error?.message || "error"} ***`);
    return;
  }
  fillOptionsForm(json.data);
  activateTab(initialTabId);
  ($("targetOptionsDialog") as HTMLDialogElement).showModal();
}

export async function saveTargetOptions(): Promise<void> {
  readStudioRunConfigInputs();
  if (!state.targetOptions) {
    ($("targetOptionsDialog") as HTMLDialogElement).close();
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

  $("optStatusMsg").textContent = "保存中…";
  markTabSaving(updated.project_path);
  let json: any;
  try {
    ({ json } = await api("/api/project/options/save", {
      method: "POST",
      body: JSON.stringify({ path: updated.project_path, options: updated }),
    }));
  } finally {
    unmarkTabSaving(updated.project_path);
  }
  if (!json.ok) {
    $("optStatusMsg").textContent = `保存失败: ${json.error?.message || "error"}`;
    return;
  }
  markProjectConfigSaved();
  if (json.data?.project) {
    state.project = json.data.project;
    state.activeTarget = (state.project.targets || []).find((t: any) => t.name === updated.target_name) || state.project.targets?.[0] || null;
    renderProjectTree();
    renderPacks();
  }
  ($("targetOptionsDialog") as HTMLDialogElement).close();
  logEvent(`Saved Options for Target '${updated.target_name}'`, "ok");
  await refreshMemoryUsage();
}

export function initTargetOptionsEvents(): void {
  $("optCancelBtn").addEventListener("click", () => ($("targetOptionsDialog") as HTMLDialogElement).close());
  $("optOkBtn").addEventListener("click", saveTargetOptions);
  $("optDefaultsBtn").addEventListener("click", () => {
    if (state.targetOptions) fillOptionsForm(state.targetOptions);
    $("optStatusMsg").textContent = "已还原为当前保存值。";
  });
  $("opt_d_preset").addEventListener("change", (e: any) => {
    if (e.target.value !== "__custom__") {
      $("opt_d_pmon").value = e.target.value;
      if (state.targetOptions) state.targetOptions.debug.driver_dll = e.target.value;
    }
  });
  $("opt_d_pmon").addEventListener("input", (e: any) => syncDebuggerPresetSelect(e.target.value));
  $("openDriverSetupBtn").addEventListener("click", () => openDriverSetup("tds-tab-debug"));
  $("openFlashSetupBtn").addEventListener("click", () => openDriverSetup("tds-tab-flash"));
  $("refreshProbesBtn").addEventListener("click", refreshProbeDropdowns);
  $("opt_c_includes_btn")?.addEventListener("click", () => {
    openFolderSetupDialog({
      inputId: "opt_c_includes",
      subtitle: "Setup Compiler Include Paths:",
      onApply: updateControlPreviews,
    });
  });
  $("opt_a_includes_btn")?.addEventListener("click", () => {
    openFolderSetupDialog({
      inputId: "opt_a_includes",
      subtitle: "Setup Assembler Include Paths:",
      onApply: updateControlPreviews,
    });
  });
  for (const id of [
    "opt_use_ac6", "opt_c_optim", "opt_c_otime", "opt_c_one_elf", "opt_c_c99", "opt_c_gnu",
    "opt_c_defines", "opt_c_includes", "opt_c_misc", "opt_a_thumb", "opt_a_interw",
    "opt_a_defines", "opt_a_misc", "opt_l_umf", "opt_l_scatter", "opt_l_ro_base",
    "opt_l_rw_base", "opt_l_repfail", "opt_l_disabled_warn", "opt_l_misc",
  ]) {
    const node = $(id);
    if (node) {
      node.addEventListener("input", updateControlPreviews);
      node.addEventListener("change", updateControlPreviews);
    }
  }
}
