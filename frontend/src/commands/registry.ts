import { $, el } from "../core/state";
import type {
  CommandSpec,
  KeybindingSpec,
  MenuContribution,
  PanelContribution,
  ToolbarContribution,
} from "../core/types";

export class CommandRegistry {
  private commands = new Map<string, CommandSpec>();
  private keybindings: KeybindingSpec[] = [];

  registerCommand(spec: CommandSpec): void {
    this.commands.set(spec.id, spec);
  }

  get(id: string): CommandSpec | undefined {
    return this.commands.get(id);
  }

  listCommands(): CommandSpec[] {
    return Array.from(this.commands.values());
  }

  execute(id: string, ...args: any[]): any {
    const cmd = this.commands.get(id);
    if (!cmd) return undefined;
    return cmd.run(...args);
  }

  registerKeybinding(spec: KeybindingSpec): void {
    this.keybindings.push(spec);
  }

  dispatchKeyEvent(e: KeyboardEvent): boolean {
    const key = e.key.toLowerCase();
    for (const kb of this.keybindings) {
      const keyMatch = kb.key.toLowerCase() === key || (kb.code !== undefined && e.code === kb.code);
      if (!keyMatch) continue;
      if (Boolean(kb.ctrl) !== (e.ctrlKey || e.metaKey)) continue;
      if (Boolean(kb.shift) !== e.shiftKey) continue;
      if (Boolean(kb.alt) !== e.altKey) continue;
      if (kb.when && !kb.when(e)) continue;
      e.preventDefault();
      e.stopPropagation();
      this.execute(kb.command);
      return true;
    }
    return false;
  }

  contributeMenu(item: MenuContribution): void {
    if (item.run && !this.commands.has(item.id)) {
      this.registerCommand({
        id: item.id,
        title: item.label,
        category: item.menuId,
        shortcut: item.shortcut,
        run: item.run,
      });
    }
    const container = document.querySelector(`#menu-${item.menuId} [focusgroup]`);
    if (!container) return;
    const children: Array<Node | string> = [item.label];
    if (item.shortcut) {
      children.push(el("span", { class: "hint", "aria-hidden": "true", text: item.shortcut }));
    }
    const btn = el("button", { type: "button", "data-cmd": item.id }, children);
    btn.addEventListener("click", () => {
      closeOpenMenus();
      this.execute(item.id);
    });
    container.appendChild(btn);
  }

  contributeToolbar(item: ToolbarContribution): void {
    const bar = document.querySelector(".action-bar");
    if (!bar) return;
    const btn = el("button", {
      id: item.id,
      type: "button",
      class: "btn",
      title: item.title || item.label,
      text: item.label,
      onclick: () => this.execute(item.command),
    });
    bar.appendChild(btn);
  }

  contributePanel(item: PanelContribution): void {
    const tablist = document.querySelector(".bottom-drawer .tablist");
    const panelsRoot = document.querySelector(".bottom-drawer .tabs");
    if (!tablist || !panelsRoot) return;
    const tabId = `btab-ext-${item.id}`;
    const btn = el("button", {
      type: "button",
      role: "tab",
      id: tabId,
      "aria-selected": "false",
      class: "tab-btn",
      text: item.title,
    });
    const panel = el("div", {
      role: "tabpanel",
      "aria-labelledby": tabId,
      class: "tabpanel",
      hidden: "",
    });
    tablist.appendChild(btn);
    panelsRoot.appendChild(panel);
    btn.addEventListener("click", () => {
      tablist.querySelectorAll('[role="tab"]').forEach((t) => {
        t.setAttribute("aria-selected", t === btn ? "true" : "false");
      });
      panelsRoot.querySelectorAll(':scope > [role="tabpanel"]').forEach((p) => {
        (p as HTMLElement).hidden = p !== panel;
      });
      item.onShow?.(panel);
    });
  }
}

function closeOpenMenus(): void {
  document.querySelectorAll(".menu-popover").forEach((m: any) => {
    try { if (m.matches(":popover-open")) m.hidePopover(); } catch { /* ignore */ }
  });
}

export const commandRegistry = new CommandRegistry();
