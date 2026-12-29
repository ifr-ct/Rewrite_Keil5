import { $ } from "../core/state";
import { closeAllMenus, positionMenuFallback } from "../core/shell";
import { commandRegistry } from "./registry";

export function initMenubar(): void {
  const bar = $("ideMenubar");
  if (!bar) return;
  const triggers = Array.from(bar.querySelectorAll(".menubar-trigger")) as HTMLElement[];
  const menuFor = (btn: HTMLElement) => document.getElementById(btn.getAttribute("commandfor") || "") as any;
  const hasInvokers = "commandForElement" in HTMLButtonElement.prototype;

  triggers.forEach((btn, idx) => {
    const pop = menuFor(btn);
    if (!pop) return;
    if (!hasInvokers) {
      btn.addEventListener("click", () => {
        const open = pop.matches(":popover-open");
        closeAllMenus();
        if (!open) pop.showPopover({ source: btn });
      });
    }
    pop.addEventListener("toggle", (e: any) => {
      const isOpen = e.newState === "open";
      btn.setAttribute("aria-expanded", isOpen ? "true" : "false");
      if (isOpen) positionMenuFallback(pop, btn);
    });
    btn.addEventListener("pointerenter", () => {
      const anyOpen = triggers.some((t) => menuFor(t)?.matches(":popover-open"));
      if (anyOpen && !pop.matches(":popover-open")) {
        closeAllMenus();
        try { pop.showPopover({ source: btn }); } catch { /* ignore */ }
      }
    });
    btn.addEventListener("keydown", (e: KeyboardEvent) => {
      if (e.key === "ArrowRight") {
        e.preventDefault();
        const nxt = triggers[(idx + 1) % triggers.length];
        closeAllMenus();
        nxt.focus();
        try { menuFor(nxt)?.showPopover({ source: nxt }); } catch { /* ignore */ }
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        const prv = triggers[(idx - 1 + triggers.length) % triggers.length];
        closeAllMenus();
        prv.focus();
        try { menuFor(prv)?.showPopover({ source: prv }); } catch { /* ignore */ }
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        if (!pop.matches(":popover-open")) {
          try { pop.showPopover({ source: btn }); } catch { /* ignore */ }
        }
        (pop.querySelector("button") as HTMLElement | null)?.focus();
      }
    });
  });

  if (!("focusGroup" in HTMLElement.prototype)) {
    document.querySelectorAll('[focusgroup~="menu"]').forEach((group) => {
      group.setAttribute("role", "menu");
      group.querySelectorAll("button:not([role])").forEach((item) => item.setAttribute("role", "menuitem"));
      group.addEventListener("keydown", (event: any) => {
        if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) return;
        const items = [...group.querySelectorAll("button")].filter((x: any) => !x.disabled) as HTMLElement[];
        const cur = items.indexOf(document.activeElement as HTMLElement);
        if (cur < 0) return;
        const next = event.key === "Home" ? 0
          : event.key === "End" ? items.length - 1
          : (cur + (event.key === "ArrowUp" ? -1 : 1) + items.length) % items.length;
        event.preventDefault();
        items[next].focus({ preventScroll: true });
      });
    });
  }

  bar.querySelectorAll("[data-cmd]").forEach((item) => {
    item.addEventListener("click", () => {
      const cmd = (item as HTMLElement).dataset.cmd;
      closeAllMenus();
      if (cmd) commandRegistry.execute(cmd);
    });
  });

  bar.addEventListener("keydown", (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      const openBtn = triggers.find((t) => menuFor(t)?.matches(":popover-open"));
      if (openBtn) { closeAllMenus(); openBtn.focus(); }
    }
  });
}
