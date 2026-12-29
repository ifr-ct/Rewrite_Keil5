import { $, api, el, logEvent, state } from "../core/state";

export async function loadSvdTree(peripheral?: string): Promise<void> {
  const meta = $("svdMeta");
  const sel = $("svdPeriphSelect");
  const projPath = state.project?.project_path || "";
  const target = state.activeTarget?.name || undefined;
  const device = state.activeTarget?.device || state.runConfig.chip.trim() || undefined;
  const { json } = await api("/api/svd/tree", {
    method: "POST",
    body: JSON.stringify({
      project_path: projPath || undefined,
      target,
      device,
      peripheral: peripheral || undefined,
    }),
  });
  if (!json.ok) {
    meta.textContent = json.error?.message || "未找到 CMSIS-SVD 文件。";
    sel.replaceChildren();
    $("svdRegList").replaceChildren();
    return;
  }
  state.svdPath = json.data.svd_path;
  state.svdRegisters = json.data.registers || [];
  const baseName = state.svdPath.split(/[\\/]/).pop() || state.svdPath;
  meta.textContent = `SVD: ${baseName} (${(json.data.peripherals || []).length} 外设)`;

  if (!peripheral) {
    sel.replaceChildren();
    for (const p of json.data.peripherals || []) {
      sel.appendChild(el("option", {
        value: p.name,
        text: `${p.name} (${p.register_count}) @ 0x${p.base_address.toString(16)}`,
      }));
    }
    if (json.data.active_peripheral) sel.value = json.data.active_peripheral;
  }
  renderSvdRegisters();
}

export function renderSvdRegisters(): void {
  const list = $("svdRegList");
  list.replaceChildren();
  const filter = $("svdFilterInput").value.trim().toLowerCase();
  const regs = state.svdRegisters.filter((r: any) =>
    !filter || r.name.toLowerCase().includes(filter) || (r.description || "").toLowerCase().includes(filter),
  );
  if (!regs.length) {
    list.appendChild(el("div", { class: "muted small", text: "无匹配寄存器。" }));
    return;
  }
  for (const r of regs) {
    const key = `${r.peripheral}.${r.name}`;
    const valText = state.svdValues[key] || "—";
    const header = el("div", { class: "section-row" }, [
      el("strong", { class: "mono small", text: r.name }),
      el("span", { class: "mono muted small", text: `0x${r.address.toString(16).padStart(8, "0")}` }),
    ]);
    const actions = el("div", { class: "section-row" }, [
      el("span", { class: "mono small", text: `值: ${valText}` }),
      el("button", {
        type: "button",
        class: "btn btn-xs",
        text: r.has_read_side_effect ? "副作用阻止" : "读取",
        disabled: !state.activeSession || r.has_read_side_effect ? "" : null,
        title: r.has_read_side_effect ? `readAction=${r.read_action}：禁止自动读取` : (state.activeSession ? "通过 SWD 安全单次读取" : "进入 Live Debug 后可读取"),
        onclick: () => readSvdRegister(r),
      }),
    ]);
    const card = el("div", { class: "svd-reg-card" }, [header]);
    if (r.has_read_side_effect) {
      card.appendChild(el("span", { class: "svd-badge-warn", text: `⚠ 读副作用 (${r.read_action || "clear"})` }));
    }
    if (r.description) {
      card.appendChild(el("div", { class: "muted small", text: r.description }));
    }
    card.appendChild(actions);
    if ((r.fields || []).length) {
      const det = el("details", { class: "svd-field-list" }, [
        el("summary", { text: `${r.fields.length} 位域` }),
      ]);
      for (const f of r.fields) {
        det.appendChild(el("div", {
          class: "mono",
          text: `[${f.bit_offset + f.bit_width - 1}:${f.bit_offset}] ${f.name}`,
        }));
      }
      card.appendChild(det);
    }
    list.appendChild(card);
  }
}

export async function readSvdRegister(reg: any): Promise<void> {
  if (!state.activeSession) return;
  const { json } = await api("/api/svd/read", {
    method: "POST",
    body: JSON.stringify({
      svd_path: state.svdPath,
      peripheral: reg.peripheral,
      register: reg.name,
    }),
  });
  const key = `${reg.peripheral}.${reg.name}`;
  if (!json.ok) {
    state.svdValues[key] = "BLOCKED";
    logEvent(`SVD read blocked for ${key}: ${json.error?.message || "error"}`, "error");
  } else {
    const val = json.data?.raw_value ?? json.data?.value;
    state.svdValues[key] = typeof val === "number" ? `0x${val.toString(16).padStart(8, "0")}` : JSON.stringify(val);
    logEvent(`SVD read ${key} = ${state.svdValues[key]}`, "ok");
  }
  renderSvdRegisters();
}
