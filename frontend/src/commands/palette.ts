import { createFileIcon } from "../core/fileIcons";
import { $, api, el, state } from "../core/state";
import { commandRegistry } from "./registry";
import { jumpToLine, openEditorFile } from "../editor/tabs";
import { addWatch } from "../debug/live";

export function openPalette(prefix = ""): void {
  const dlg = $("paletteDialog") as HTMLDialogElement;
  $("paletteInput").value = prefix;
  renderPaletteItems();
  dlg.showModal();
  $("paletteInput").focus();
}

export async function renderPaletteItems(): Promise<void> {
  const raw = $("paletteInput").value.trim();
  const cmdOnly = raw.startsWith(">");
  const symOnly = raw.startsWith("@");
  const q = (cmdOnly || symOnly ? raw.slice(1) : raw).trim().toLowerCase();
  const items: Array<{ kind: string; label: string; hint: string; run: () => any }> = [];

  if (symOnly) {
    const tab = state.openTabs.find((t) => t.path === state.activeTabPath);
    if (tab) {
      const { json } = await api("/api/lang/file_symbols", {
        method: "POST",
        body: JSON.stringify({ file: tab.path, content: tab.content }),
      });
      for (const s of json.ok && Array.isArray(json.data) ? json.data : []) {
        if (!q || s.name.toLowerCase().includes(q)) {
          items.push({ kind: s.kind.toUpperCase(), label: s.name, hint: `Ln ${s.line}`, run: () => jumpToLine(s.line) });
        }
      }
    }
  } else {
    for (const c of commandRegistry.listCommands()) {
      const fullLabel = c.category ? `${c.category}: ${c.title}` : c.title;
      if (!q || fullLabel.toLowerCase().includes(q) || c.id.toLowerCase().includes(q)) {
        items.push({ kind: "CMD", label: fullLabel, hint: c.shortcut || "", run: () => commandRegistry.execute(c.id) });
      }
    }

    if (!cmdOnly) {
      for (const f of state.activeTarget?.files || []) {
        const base = f.path.split(/[\\/]/).pop() || f.path;
        if (!q || base.toLowerCase().includes(q) || f.group.toLowerCase().includes(q)) {
          items.push({ kind: "FILE", label: base, hint: f.group, run: () => openEditorFile(f.resolved_path, null, null) });
        }
      }
      for (const v of state.symbolsCache.slice(0, 80)) {
        if (!q || v.name.toLowerCase().includes(q)) {
          items.push({
            kind: "SYM",
            label: v.name,
            hint: v.address != null ? `0x${v.address.toString(16)} → W1` : "W1",
            run: () => addWatch(1, v),
          });
        }
      }
    }
  }

  state.paletteItems = items.slice(0, 40);
  state.paletteIndex = 0;
  const box = $("paletteResults");
  box.replaceChildren();
  state.paletteItems.forEach((item, idx) => {
    const labelContent = item.kind === "FILE"
      ? el("span", { style: "display:inline-flex;align-items:center;gap:6px;min-inline-size:0" }, [
          createFileIcon(item.label),
          el("span", { text: item.label }),
        ])
      : el("span", { text: `[${item.kind}] ${item.label}` });
    box.appendChild(el("button", {
      type: "button",
      class: idx === 0 ? "palette-item active" : "palette-item",
      role: "option",
      onclick: () => { $("paletteDialog").close(); item.run(); },
    }, [
      labelContent,
      el("span", { class: "muted small mono", text: item.hint }),
    ]));
  });
}

export function highlightPaletteIndex(idx: number): void {
  const btns = Array.from($("paletteResults").querySelectorAll(".palette-item")) as HTMLElement[];
  if (!btns.length) return;
  state.paletteIndex = (idx + btns.length) % btns.length;
  btns.forEach((b, i) => b.classList.toggle("active", i === state.paletteIndex));
  btns[state.paletteIndex].scrollIntoView({ block: "nearest" });
}
