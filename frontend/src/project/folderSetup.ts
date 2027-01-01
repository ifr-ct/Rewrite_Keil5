import { $, api, el, state } from "../core/state";

interface FolderSetupOptions {
  inputId: string;
  subtitle?: string;
  onApply?: () => void;
}

let activeOpts: FolderSetupOptions | null = null;
let items: string[] = [];
let selectedIdx = -1;
let editingIdx = -1;

function renderList(): void {
  const list = $("fsList") as HTMLElement | null;
  if (!list) return;
  list.replaceChildren();
  items.forEach((val, idx) => {
    const isSel = idx === selectedIdx;
    const isEdit = idx === editingIdx;
    const row = el("div", {
      class: isSel ? "fsetup-row selected" : "fsetup-row",
      role: "option",
      "aria-selected": isSel ? "true" : "false",
      onclick: () => {
        selectedIdx = idx;
        renderList();
      },
      ondblclick: () => {
        selectedIdx = idx;
        editingIdx = idx;
        renderList();
      },
    });

    if (isEdit) {
      const inp = el("input", {
        type: "text",
        class: "fsetup-row-input mono",
        value: val,
        placeholder: "../path/to/include",
      }) as HTMLInputElement;
      inp.addEventListener("input", () => { items[idx] = inp.value; });
      inp.addEventListener("keydown", (e: KeyboardEvent) => {
        if (e.key === "Enter") {
          e.preventDefault();
          items[idx] = inp.value.trim();
          editingIdx = -1;
          renderList();
        } else if (e.key === "Escape") {
          e.preventDefault();
          editingIdx = -1;
          renderList();
        }
      });
      inp.addEventListener("click", (e) => e.stopPropagation());
      row.appendChild(inp);
      window.setTimeout(() => { inp.focus(); inp.select(); }, 0);
    } else {
      row.appendChild(el("span", {
        class: val ? "fsetup-row-text" : "fsetup-row-text muted",
        text: val || "(空路径 — 双击输入或点击右侧 … 浏览文件夹)",
        title: val,
      }));
    }

    const browseBtn = el("button", {
      type: "button",
      class: "btn btn-xs opt-ellipsis-btn",
      text: "…",
      title: "浏览文件夹",
      onclick: async (e: MouseEvent) => {
        e.stopPropagation();
        selectedIdx = idx;
        const { json } = await api("/api/dialog/open", {
          method: "POST",
          body: JSON.stringify({
            kind: "folder",
            initial_dir: state.project?.base_dir || undefined,
            base_dir: state.project?.base_dir || undefined,
          }),
        });
        if (json.ok && !json.data?.cancelled) {
          const chosen = json.data.rel_path || json.data.path || "";
          if (chosen) {
            items[idx] = chosen;
            editingIdx = -1;
            renderList();
          }
        }
      },
    });
    row.appendChild(browseBtn);
    list.appendChild(row);
  });
}

export function openFolderSetupDialog(opts: FolderSetupOptions): void {
  const input = document.getElementById(opts.inputId) as HTMLInputElement | HTMLTextAreaElement | null;
  const dlg = $("folderSetupDialog") as HTMLDialogElement | null;
  if (!input || !dlg) return;
  activeOpts = opts;
  $("fsetupSubtitle").textContent = opts.subtitle || "Setup Compiler Include Paths:";
  items = (input.value || "")
    .split(";")
    .map((s) => s.trim())
    .filter(Boolean);
  selectedIdx = items.length ? 0 : -1;
  editingIdx = -1;
  renderList();
  dlg.showModal();
}

export function initFolderSetupEvents(): void {
  const dlg = $("folderSetupDialog") as HTMLDialogElement | null;
  if (!dlg) return;
  $("fsAddBtn")?.addEventListener("click", () => {
    const insertAt = selectedIdx >= 0 ? selectedIdx + 1 : items.length;
    items.splice(insertAt, 0, "");
    selectedIdx = insertAt;
    editingIdx = insertAt;
    renderList();
  });
  $("fsDelBtn")?.addEventListener("click", () => {
    if (selectedIdx < 0 || selectedIdx >= items.length) return;
    items.splice(selectedIdx, 1);
    editingIdx = -1;
    if (selectedIdx >= items.length) selectedIdx = items.length - 1;
    renderList();
  });
  $("fsUpBtn")?.addEventListener("click", () => {
    if (selectedIdx <= 0 || selectedIdx >= items.length) return;
    editingIdx = -1;
    [items[selectedIdx - 1], items[selectedIdx]] = [items[selectedIdx], items[selectedIdx - 1]];
    selectedIdx -= 1;
    renderList();
  });
  $("fsDownBtn")?.addEventListener("click", () => {
    if (selectedIdx < 0 || selectedIdx >= items.length - 1) return;
    editingIdx = -1;
    [items[selectedIdx + 1], items[selectedIdx]] = [items[selectedIdx], items[selectedIdx + 1]];
    selectedIdx += 1;
    renderList();
  });
  $("fsCancelBtn")?.addEventListener("click", () => dlg.close());
  $("fsOkBtn")?.addEventListener("click", () => {
    if (activeOpts) {
      const input = document.getElementById(activeOpts.inputId) as HTMLInputElement | HTMLTextAreaElement | null;
      if (input) {
        input.value = items.map((s) => s.trim()).filter(Boolean).join(";");
        input.dispatchEvent(new Event("input", { bubbles: true }));
      }
      activeOpts.onApply?.();
    }
    dlg.close();
  });
}
