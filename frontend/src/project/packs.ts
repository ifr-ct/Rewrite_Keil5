import { $, api, el, logEvent, state } from "../core/state";

let packsOverview: any = null;

export async function loadPacks(): Promise<void> {
  const projPath = state.project?.project_path || "";
  const target = state.activeTarget?.name || "";
  const params = new URLSearchParams();
  if (projPath) params.set("project_path", projPath);
  if (target) params.set("target", target);
  const { json } = await api(`/api/packs/list?${params.toString()}`);
  if (!json.ok) {
    logEvent(`Packs scan failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  packsOverview = json.data;
  renderPacks();
}

export function renderPacks(): void {
  const rootInfo = $("packRootInfo");
  const projList = $("packList");
  const instList = $("installedPackList");
  const filterInput = $("packFilterInput") as HTMLInputElement | null;
  if (!projList) return;

  projList.replaceChildren();
  if (instList) instList.replaceChildren();

  if (rootInfo && packsOverview) {
    rootInfo.textContent = `默认安装目录: ${packsOverview.default_root || "(未配置)"} · 已安装 ${packsOverview.installed_packs?.length || 0} 个`;
  }

  const projectPacks: any[] = packsOverview?.project_packs
    || (state.activeTarget?.packs || []).map((p: any) => ({
      vendor: p.vendor,
      name: p.name,
      version: p.version,
      installed: false,
      exact_match: false,
      installed_versions: [],
      download_url: `https://www.keil.com/pack/${p.vendor}.${p.name}.${p.version}.pack`,
    }));

  if (!projectPacks.length) {
    projList.appendChild(el("div", { class: "muted small", text: "无 Pack/RTE 引用。" }));
  } else {
    for (const p of projectPacks) {
      const badgeCls = p.installed ? "pack-badge-ok" : "pack-badge-miss";
      const badgeText = p.exact_match ? "已安装" : p.installed ? `已装 (${(p.installed_versions || []).join(",")})` : "未安装";
      const card = el("div", { class: "seg-item mono" }, [
        el("div", { class: "pack-card-head" }, [
          el("strong", { text: `${p.vendor}::${p.name}` }),
          el("span", { class: badgeCls, text: badgeText }),
        ]),
        el("div", { class: "pack-card-head" }, [
          el("span", { class: "muted", text: `version ${p.version}` }),
          !p.exact_match
            ? el("button", {
              type: "button",
              class: "btn btn-xs",
              text: "安装",
              onclick: () => openPackInstallDialog(p.download_url),
            })
            : null,
        ]),
      ]);
      projList.appendChild(card);
    }
  }

  if (instList) {
    const q = (filterInput?.value || "").trim().toLowerCase();
    const installed: any[] = (packsOverview?.installed_packs || []).filter((p: any) => {
      if (!q) return true;
      return `${p.vendor} ${p.name} ${p.version} ${p.description}`.toLowerCase().includes(q);
    });
    if (!installed.length) {
      instList.appendChild(el("div", { class: "muted small", text: "未检测到匹配的已安装 Packs。" }));
    } else {
      for (const p of installed.slice(0, 80)) {
        instList.appendChild(el("div", { class: "seg-item mono" }, [
          el("div", { class: "pack-card-head" }, [
            el("strong", { text: `${p.vendor}::${p.name}` }),
            el("button", {
              type: "button",
              class: "btn btn-xs",
              text: "卸载",
              onclick: () => uninstallPack(p),
            }),
          ]),
          el("div", { class: "muted", text: `v${p.version} · SVD:${p.svd_count} FLM:${p.flm_count}` }),
        ]));
      }
    }
  }
}

export function openPackInstallDialog(prefillUrl = ""): void {
  const dlg = $("packInstallDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  const sel = $("packInstallRoot") as HTMLSelectElement;
  sel.replaceChildren();
  const roots: string[] = packsOverview?.pack_roots || [];
  if (roots.length) {
    for (const r of roots) {
      const opt = el("option", { value: r, text: r }) as HTMLOptionElement;
      if (r === packsOverview?.default_root) opt.selected = true;
      sel.appendChild(opt);
    }
  } else {
    sel.appendChild(el("option", { value: "", text: "(使用默认目录)" }));
  }
  ($("packUrlInput") as HTMLInputElement).value = prefillUrl;
  $("packInstallStatus").textContent = "";
  renderCatalogResults(packsOverview?.catalog || []);
  dlg.showModal();
}

function renderCatalogResults(entries: any[]): void {
  const box = $("packCatalogResults");
  box.replaceChildren();
  if (!entries.length) {
    box.appendChild(el("div", { class: "muted small", text: "无匹配目录项。" }));
    return;
  }
  for (const e of entries) {
    box.appendChild(el("div", { class: "seg-item mono" }, [
      el("div", { class: "pack-card-head" }, [
        el("strong", { text: `${e.vendor}::${e.name} @ ${e.version}` }),
        el("button", {
          type: "button",
          class: "btn btn-primary btn-xs",
          text: "下载安装",
          onclick: () => installPackFromUrl(e.url),
        }),
      ]),
      el("div", { class: "muted small", text: e.description || e.url }),
    ]));
  }
}

export async function installPackFromUrl(url: string): Promise<void> {
  const trimmed = url.trim();
  if (!trimmed) {
    $("packInstallStatus").textContent = "请输入 HTTPS .pack 下载地址。";
    return;
  }
  const pack_root = ($("packInstallRoot") as HTMLSelectElement).value || undefined;
  $("packInstallStatus").textContent = `正在下载并安装: ${trimmed} …`;
  const { json } = await api("/api/packs/install", {
    method: "POST",
    body: JSON.stringify({ source: "url", url: trimmed, pack_root }),
  });
  if (!json.ok) {
    $("packInstallStatus").textContent = `安装失败: ${json.error?.message || "error"}`;
    logEvent(`Pack install failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  const p = json.data;
  $("packInstallStatus").textContent = `已安装 ${p.vendor}::${p.name}@${p.version} (SVD:${p.svd_count} FLM:${p.flm_count})`;
  logEvent(`Installed pack ${p.vendor}::${p.name}@${p.version}`, "ok");
  await loadPacks();
}

export async function installLocalPack(): Promise<void> {
  const { json: pick } = await api("/api/dialog/open", {
    method: "POST",
    body: JSON.stringify({ kind: "pack", initial_dir: state.project?.base_dir || undefined }),
  });
  if (!pick.ok || pick.data?.cancelled || !pick.data?.path) return;
  const pack_root = ($("packInstallRoot") as HTMLSelectElement).value || undefined;
  $("packInstallStatus").textContent = `正在安装本地包: ${pick.data.path} …`;
  const { json } = await api("/api/packs/install", {
    method: "POST",
    body: JSON.stringify({ source: "local", local_path: pick.data.path, pack_root }),
  });
  if (!json.ok) {
    $("packInstallStatus").textContent = `安装失败: ${json.error?.message || "error"}`;
    logEvent(`Local pack install failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  const p = json.data;
  $("packInstallStatus").textContent = `已安装 ${p.vendor}::${p.name}@${p.version}`;
  logEvent(`Installed local pack ${p.vendor}::${p.name}@${p.version}`, "ok");
  await loadPacks();
}

export async function uninstallPack(p: any): Promise<void> {
  if (!window.confirm(`确定卸载 ${p.vendor}::${p.name}@${p.version}？`)) return;
  const { json } = await api("/api/packs/uninstall", {
    method: "POST",
    body: JSON.stringify({
      pack_root: p.root,
      vendor: p.vendor,
      name: p.name,
      version: p.version,
    }),
  });
  if (!json.ok) {
    logEvent(`Pack uninstall failed: ${json.error?.message || "error"}`, "error");
    return;
  }
  logEvent(`Uninstalled pack ${p.vendor}::${p.name}@${p.version}`, "ok");
  await loadPacks();
}

export async function searchPackCatalog(): Promise<void> {
  const query = ($("packCatalogQuery") as HTMLInputElement).value.trim();
  const online = ($("packSearchOnlineChk") as HTMLInputElement).checked;
  $("packInstallStatus").textContent = online ? "正在联网检索 index.pidx…" : "正在筛选目录…";
  const { json } = await api("/api/packs/search", {
    method: "POST",
    body: JSON.stringify({ query, online }),
  });
  if (!json.ok) {
    $("packInstallStatus").textContent = `检索失败: ${json.error?.message || "error"}`;
    return;
  }
  renderCatalogResults(json.data?.entries || []);
  $("packInstallStatus").textContent = json.data?.online_error
    ? `联网失败，已回退内置目录: ${json.data.online_error}`
    : `找到 ${(json.data?.entries || []).length} 项`;
}

export function initPacksEvents(): void {
  $("openPackInstallBtn")?.addEventListener("click", () => openPackInstallDialog(""));
  $("refreshPacksBtn")?.addEventListener("click", loadPacks);
  $("packFilterInput")?.addEventListener("input", renderPacks);
  $("packInstallUrlBtn")?.addEventListener("click", () => {
    installPackFromUrl(($("packUrlInput") as HTMLInputElement).value);
  });
  $("packInstallLocalBtn")?.addEventListener("click", installLocalPack);
  $("packSearchBtn")?.addEventListener("click", searchPackCatalog);
  $("packCatalogQuery")?.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      searchPackCatalog();
    }
  });
}
