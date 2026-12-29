import { $, activateTab, api, el, logEvent, state } from "../core/state";

export function syncDebuggerPresetSelect(dll: string): void {
  const sel = $("opt_d_preset");
  if (!sel) return;
  const match = Array.from(sel.options as HTMLOptionsCollection).find(
    (opt) => opt.value.toLowerCase() === (dll || "").trim().toLowerCase(),
  );
  sel.value = match ? match.value : "__custom__";
}

export function driverTitleForDll(dll: string): [string, string] {
  const low = (dll || "").toLowerCase();
  if (low.includes("st-link") || low.includes("stlink")) return ["ST-Link Cortex-M Target Driver Setup", "ST-LINKIII-KEIL_SWO"];
  if (low.includes("jl2cm3") || low.includes("jlink")) return ["J-Link Cortex-M Target Driver Setup", "JL2CM3"];
  if (low.includes("ul2cm3") || low.includes("ulink")) return ["ULINK2/ME Cortex-M Target Driver Setup", "UL2CM3"];
  return ["CMSIS-DAP Cortex-M Target Driver Setup", "CMSIS_AGDI"];
}

export async function refreshProbeDropdowns(): Promise<void> {
  const { json } = await api("/api/probes/list");
  const probes = json.ok && json.data?.probes ? json.data.probes : [];
  state.availableProbes = probes.map((p: any) => ({ serial: p.serial, identifier: p.identifier }));
  for (const selId of ["opt_live_probe", "eraseProbe"]) {
    const sel = $(selId);
    if (!sel) continue;
    const prev = sel.value;
    sel.replaceChildren();
    for (const p of probes) {
      sel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
    }
    sel.appendChild(el("option", { value: "sim-ide", text: "Simulated STM32H723 (sim-ide)" }));
    if (prev && Array.from(sel.options as HTMLOptionsCollection).some((o) => o.value === prev)) sel.value = prev;
  }
  const tdsSel = $("tds_adapter");
  if (tdsSel) {
    const prev = tdsSel.value;
    tdsSel.replaceChildren(el("option", { value: "Any", text: "Any" }));
    for (const p of probes) {
      tdsSel.appendChild(el("option", { value: p.serial, text: `${p.identifier} (${p.serial})` }));
    }
    tdsSel.appendChild(el("option", { value: "sim-ide", text: "Simulated CMSIS-DAP (sim-ide)" }));
    if (prev && Array.from(tdsSel.options as HTMLOptionsCollection).some((o) => o.value === prev)) tdsSel.value = prev;
  }
  logEvent(`Probes refreshed: ${probes.length} hardware + sim-ide.`);
}

const tdsState = {
  devices: [] as any[],
  selectedDev: -1,
  algorithms: [] as any[],
  selectedAlgo: -1,
};

export function defaultDriverSetup(): any {
  return {
    driver_key: "CMSIS_AGDI",
    raw_reg_string: "",
    debug: {
      adapter_name: "Any", serial_no: "Any", firmware_version: "", swj: true,
      port: "SW", max_clock_khz: 5000, auto_detect_devices: true, ap_index: 0,
      devices: [], connect_mode: "normal", reset_mode: "sysresetreq",
      reset_after_connect: true, stop_after_reset: false, log_debug_accesses: false,
      cache_code: true, cache_memory: true, verify_code_download: false, download_to_flash: false,
    },
    trace: {
      core_clock_mhz: "10.0", trace_enable: false, trace_port: "swo_manchester",
      swo_autodetect: true, swo_prescaler: 7, swo_clock_mhz: "10.0",
      timestamps_enable: false, timestamps_prescaler: 0,
      pc_sampling_enable: false, pc_sampling_prescaler: 0,
      trace_events_mask: 0x1F, itm_enable_mask: 0xFFFFFFFF, itm_privilege_mask: 0x08,
    },
    flash: {
      erase_mode: "erase_sectors", program: true, verify: true, reset_and_run: true,
      ram_start: "0x20000000", ram_size: "0x00008000", algorithms: [],
    },
    pack: { enable_dbgconf: false, stop_on_error: false, dbgconf_path: "", pack_id: "", pack_url: "" },
  };
}

export function renderTdsDevices(): void {
  const tbody = $("tdsDevTableBody");
  tbody.replaceChildren();
  if (!tdsState.devices.length) {
    tbody.appendChild(el("tr", {}, [
      el("td", { colspan: "3", class: "muted", text: "No Debug Unit Device found" }),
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
      },
    }, [
      el("td", { text: d.idcode || "—" }),
      el("td", { text: d.device_name || "—" }),
      el("td", { text: String(d.ir_len ?? 0) }),
    ]));
  });
}

export function renderTdsAlgorithms(): void {
  const tbody = $("tdsAlgoTableBody");
  tbody.replaceChildren();
  if (!tdsState.algorithms.length) {
    tbody.appendChild(el("tr", {}, [
      el("td", { colspan: "4", class: "muted", text: "(未配置 Flash 编程算法，点击 Add 添加 .FLM)" }),
    ]));
    return;
  }
  tdsState.algorithms.forEach((a, idx) => {
    tbody.appendChild(el("tr", {
      class: idx === tdsState.selectedAlgo ? "tds-selected" : "",
      onclick: () => { tdsState.selectedAlgo = idx; renderTdsAlgorithms(); },
    }, [
      el("td", { text: a.name || "—" }),
      el("td", { text: a.start || "0x08000000" }),
      el("td", { text: a.size || "0x00100000" }),
      el("td", { class: "muted", text: a.path || "—", title: a.path || "" }),
    ]));
  });
}

export function buildItmGrid(mask: number): void {
  const grid = $("tdsItmGrid");
  grid.replaceChildren();
  for (let i = 0; i < 32; i++) {
    const checked = ((mask >>> i) & 1) === 1;
    const chk = el("input", {
      type: "checkbox",
      "data-itm": String(i),
      checked: checked ? "" : null,
      onchange: () => {
        let m = 0;
        grid.querySelectorAll("input[data-itm]").forEach((c: any) => {
          if (c.checked) m |= (1 << Number(c.dataset.itm));
        });
        $("tds_itm_en").value = `0x${(m >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;
        updateTdsPreview();
      },
    });
    grid.appendChild(el("label", {}, [chk, String(i)]));
  }
}

export function updateTdsPreview(): void {
  const d = readTdsForm();
  const parts = [
    `-X"${d.debug.adapter_name}"`,
    `-U${d.debug.serial_no || "Any"}`,
    `-P${d.debug.port}`,
    `CLK=${d.debug.max_clock_khz}kHz`,
    `CONN=${d.debug.connect_mode}`,
    `RST=${d.debug.reset_mode}`,
    `ERASE=${d.flash.erase_mode}`,
    `ALGOS=${d.flash.algorithms.length}`,
  ];
  $("tdsRegPreview").textContent = `${d.driver_key}: ${parts.join(" ")}`;
}

export function fillTdsForm(setup: any): void {
  const def = defaultDriverSetup();
  const s = setup || def;
  const d = s.debug || def.debug;
  const t = s.trace || def.trace;
  const f = s.flash || def.flash;
  const p = s.pack || def.pack;

  const [title, key] = driverTitleForDll($("opt_d_pmon").value);
  $("driver-setup-title").textContent = title;
  $("tdsDriverKeyTag").textContent = key;

  $("tds_adapter").value = Array.from($("tds_adapter").options as HTMLOptionsCollection).some((o) => o.value === d.adapter_name) ? d.adapter_name : "Any";
  $("tds_serial").value = d.serial_no || "Any";
  $("tds_fw_ver").value = d.firmware_version || "";
  $("tds_swj").checked = Boolean(d.swj);
  $("tds_port").value = (d.port || "SW").toUpperCase() === "JTAG" ? "JTAG" : "SW";
  const clkStr = String(d.max_clock_khz || 5000);
  $("tds_clock").value = Array.from($("tds_clock").options as HTMLOptionsCollection).some((o) => o.value === clkStr) ? clkStr : "5000";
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

  $("tds_tr_core_clk").value = t.core_clock_mhz || "10.0";
  $("tds_tr_enable").checked = Boolean(t.trace_enable);
  $("tds_tr_port").value = t.trace_port || "swo_manchester";
  $("tds_tr_swo_auto").checked = Boolean(t.swo_autodetect);
  $("tds_tr_swo_pre").value = String(t.swo_prescaler ?? 7);
  $("tds_tr_swo_clk").value = t.swo_clock_mhz || "10.0";
  $("tds_tr_ts_en").checked = Boolean(t.timestamps_enable);
  $("tds_tr_ts_pre").value = String(t.timestamps_prescaler ?? 0);
  $("tds_tr_pc_en").checked = Boolean(t.pc_sampling_enable);
  $("tds_tr_pc_pre").value = String(t.pc_sampling_prescaler ?? 0);
  const ev = t.trace_events_mask ?? 0x1F;
  $("tds_ev_cpi").checked = (ev & 0x01) !== 0;
  $("tds_ev_exc").checked = (ev & 0x02) !== 0;
  $("tds_ev_sleep").checked = (ev & 0x04) !== 0;
  $("tds_ev_lsu").checked = (ev & 0x08) !== 0;
  $("tds_ev_fold").checked = (ev & 0x10) !== 0;
  $("tds_ev_exctrc").checked = (ev & 0x20) !== 0;
  const itmMask = (t.itm_enable_mask ?? 0xFFFFFFFF) >>> 0;
  $("tds_itm_en").value = `0x${itmMask.toString(16).toUpperCase().padStart(8, "0")}`;
  $("tds_itm_priv").value = `0x${((t.itm_privilege_mask ?? 0x08) >>> 0).toString(16).toUpperCase().padStart(2, "0")}`;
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

export function readTdsForm(): any {
  let ev = 0;
  if ($("tds_ev_cpi").checked) ev |= 0x01;
  if ($("tds_ev_exc").checked) ev |= 0x02;
  if ($("tds_ev_sleep").checked) ev |= 0x04;
  if ($("tds_ev_lsu").checked) ev |= 0x08;
  if ($("tds_ev_fold").checked) ev |= 0x10;
  if ($("tds_ev_exctrc").checked) ev |= 0x20;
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
      max_clock_khz: Number($("tds_clock").value) || 5000,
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
      download_to_flash: $("tds_dl_flash").checked,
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
      itm_enable_mask: Number.isFinite(itmEn) ? itmEn : 0xFFFFFFFF,
      itm_privilege_mask: Number.isFinite(itmPriv) ? itmPriv : 0x08,
    },
    flash: {
      erase_mode: eraseMode,
      program: $("tds_fl_prog").checked,
      verify: $("tds_fl_verify").checked,
      reset_and_run: $("tds_fl_reset").checked,
      ram_start: $("tds_ram_start").value.trim() || "0x20000000",
      ram_size: $("tds_ram_size").value.trim() || "0x00008000",
      algorithms: structuredClone(tdsState.algorithms),
    },
    pack: {
      enable_dbgconf: $("tds_pk_en").checked,
      stop_on_error: $("tds_pk_stop").checked,
      dbgconf_path: $("tds_pk_dbgconf").value.trim(),
      pack_id: $("tds_pk_id").value.trim(),
      pack_url: $("tds_pk_url").value.trim(),
    },
  };
}

export async function openDriverSetup(initialTabId = "tds-tab-debug"): Promise<void> {
  if (!state.targetOptions) return;
  await refreshProbeDropdowns();
  fillTdsForm(state.targetOptions.debug.driver_setup);
  activateTab(initialTabId);
  ($("driverSetupDialog") as HTMLDialogElement).showModal();
}

export function initDriverSetupEvents(): void {
  $("tdsCancelBtn").addEventListener("click", () => {
    $("driverSetupDialog").returnValue = "";
    ($("driverSetupDialog") as HTMLDialogElement).close();
  });
  $("tdsOkBtn").addEventListener("click", () => {
    if (state.targetOptions) {
      state.targetOptions.debug.driver_setup = readTdsForm();
      $("optStatusMsg").textContent = "Target Driver Setup 已更新（点击 OK 保存到 .uvoptx）。";
    }
    $("driverSetupDialog").returnValue = "";
    ($("driverSetupDialog") as HTMLDialogElement).close();
  });
  $("tds_refresh_adapters_btn").addEventListener("click", refreshProbeDropdowns);
  $("tds_detect_btn").addEventListener("click", async () => {
    const serial = $("tds_adapter").value === "Any" ? $("tds_serial").value.trim() : $("tds_adapter").value;
    const { json } = await api("/api/probes/detect", {
      method: "POST",
      body: JSON.stringify({
        serial: serial || "Any",
        protocol: $("tds_port").value || "SW",
        speed_khz: Number($("tds_clock").value) || 5000,
      }),
    });
    if (!json.ok) {
      $("tds_fw_ver").value = "探测失败";
      return;
    }
    const rep = json.data;
    $("tds_fw_ver").value = rep.firmware_version || rep.error || "";
    if (rep.serial && rep.probe_found) $("tds_serial").value = rep.serial;
    if (rep.devices?.length) {
      tdsState.devices = rep.devices.map((x: any) => ({ idcode: x.idcode, device_name: x.device_name, ir_len: x.ap_index || 0 }));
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
        ir_len: Number.parseInt($("tds_ap_idx").value.trim(), 10) || 0,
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
    buildItmGrid(0xFFFFFFFF);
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
    if (!algos.length) sel.appendChild(el("option", { value: "", text: "(未找到 .FLM 文件)" }));
    $("tdsFlmPicker").hidden = false;
  });
  $("tds_flm_cancel_btn").addEventListener("click", () => { $("tdsFlmPicker").hidden = true; });
  $("tds_flm_confirm_btn").addEventListener("click", () => {
    const raw = $("tds_flm_select").value;
    if (!raw) return;
    try {
      tdsState.algorithms.push(JSON.parse(raw));
      tdsState.selectedAlgo = tdsState.algorithms.length - 1;
      renderTdsAlgorithms();
      $("tdsFlmPicker").hidden = true;
      updateTdsPreview();
    } catch { /* ignore */ }
  });
  $("tds_algo_rem_btn").addEventListener("click", () => {
    if (tdsState.selectedAlgo >= 0 && tdsState.selectedAlgo < tdsState.algorithms.length) {
      tdsState.algorithms.splice(tdsState.selectedAlgo, 1);
      tdsState.selectedAlgo = tdsState.algorithms.length ? 0 : -1;
      renderTdsAlgorithms();
      updateTdsPreview();
    }
  });
  const runDbgConfAction = async (dryRun: boolean) => {
    const path = $("tds_pk_dbgconf").value.trim();
    const outEl = $("tds_pk_output");
    if (!path) {
      outEl.textContent = "请先填写 .dbgconf 文件路径。";
      return;
    }
    const chip = state.activeTarget?.device || $("opt_device")?.value.trim() || "STM32H723VGTx";
    const stopOnError = $("tds_pk_stop").checked;
    outEl.textContent = dryRun ? "正在预览 .dbgconf…" : "正在执行 .dbgconf…";
    const { json } = await api("/api/debug/dbgconf/run", {
      method: "POST",
      body: JSON.stringify({
        session_id: state.activeSession?.session_id || undefined,
        path,
        chip,
        stop_on_error: stopOnError,
        dry_run: dryRun,
      }),
    });
    if (!json.ok) {
      outEl.textContent = `失败: ${json.error?.code || ""} ${json.error?.message || "unknown"}`;
      return;
    }
    const rep = json.data;
    const lines = [
      `${rep.dry_run ? "[DRY-RUN]" : "[APPLIED]"} ${rep.chip} · writes=${rep.applied_writes} · errors=${rep.errors?.length || 0}`,
      ...(rep.actions || []).slice(0, 30).map((a: any) =>
        `  L${a.line} ${a.kind} ${a.target}${a.address != null ? ` @0x${a.address.toString(16)}` : ""}${a.value != null ? `=0x${a.value.toString(16)}` : ""}${a.error ? ` ERR:${a.error}` : ""}`,
      ),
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
