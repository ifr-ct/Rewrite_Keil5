window.MonacoEnvironment = {
  getWorkerUrl: () => "/vendor/monaco/editor.worker.js",
};

import * as monaco from "monaco-editor/esm/vs/editor/edcore.main.js";
import { MenuId, MenuRegistry } from "monaco-editor/esm/vs/platform/actions/common/actions.js";
import { CommandsRegistry } from "monaco-editor/esm/vs/platform/commands/common/commands.js";
import { ContextKeyExpr } from "monaco-editor/esm/vs/platform/contextkey/common/contextkey.js";

// Selective built-in Monarch language contributions (no heavy language workers).
import "monaco-editor/esm/vs/basic-languages/cpp/cpp.contribution.js";
import "monaco-editor/esm/vs/basic-languages/markdown/markdown.contribution.js";
import "monaco-editor/esm/vs/basic-languages/xml/xml.contribution.js";
import "monaco-editor/esm/vs/basic-languages/ini/ini.contribution.js";
import "monaco-editor/esm/vs/basic-languages/shell/shell.contribution.js";
import "monaco-editor/esm/vs/basic-languages/powershell/powershell.contribution.js";
import "monaco-editor/esm/vs/basic-languages/yaml/yaml.contribution.js";
import "monaco-editor/esm/vs/basic-languages/python/python.contribution.js";
import "monaco-editor/esm/vs/basic-languages/rust/rust.contribution.js";

// Lightweight ARM/Keil assembly Monarch tokenizer (.s, .S, .asm, .inc).
monaco.languages.register({
  id: "arm-asm",
  extensions: [".s", ".S", ".asm", ".inc"],
  aliases: ["ARM Assembly", "arm-asm", "asm"],
});
monaco.languages.setLanguageConfiguration("arm-asm", {
  comments: { lineComment: ";", blockComment: ["/*", "*/"] },
  brackets: [["(", ")"], ["[", "]"], ["{", "}"]],
});
monaco.languages.setMonarchTokensProvider("arm-asm", {
  ignoreCase: true,
  directives: [
    "area", "proc", "endp", "export", "import", "extern", "dcb", "dcd", "dcw", "dcq",
    "space", "equ", "thumb", "arm", "align", "end", "preserve8", "require8",
    "if", "else", "elif", "endif", "macro", "mend", "include", "get", "global",
    "weak", "readonly", "readwrite", "code", "data", "noinit", "entry", "ltorg",
  ],
  instructions: [
    "mov", "movs", "movw", "movt", "mvn", "ldr", "ldrb", "ldrh", "ldrsb", "ldrsh", "ldrd",
    "ldm", "ldmia", "ldmdb", "str", "strb", "strh", "strd", "stm", "stmia", "stmdb",
    "add", "adds", "adc", "sub", "subs", "sbc", "rsb", "mul", "mla", "mls", "sdiv", "udiv",
    "and", "orr", "eor", "bic", "orn", "lsl", "lsr", "asr", "ror", "rrx",
    "cmp", "cmn", "tst", "teq", "b", "bl", "bx", "blx", "cbz", "cbnz", "it", "ite", "itt",
    "beq", "bne", "bcs", "bcc", "bmi", "bpl", "bvs", "bvc", "bhi", "bls", "bge", "blt", "bgt", "ble",
    "push", "pop", "nop", "svc", "bkpt", "cpsid", "cpsie", "wfi", "wfe", "sev",
    "dsb", "dmb", "isb", "mrs", "msr", "clz", "rbit", "rev", "rev16", "revsh", "uxtb", "uxth", "sxtb", "sxth",
  ],
  registers: [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
    "r13", "r14", "r15", "sp", "lr", "pc", "psr", "apsr", "ipsr", "epsr",
    "primask", "basepri", "faultmask", "control", "msp", "psp",
  ],
  tokenizer: {
    root: [
      [/;.*$/, "comment"],
      [/\/\/.*$/, "comment"],
      [/\/\*/, "comment", "@comment"],
      [/^[ \t]*[a-zA-Z_.$][a-zA-Z0-9_.$]*:/, "type.identifier"],
      [/^\s*\.[a-zA-Z_][a-zA-Z0-9_]*/, "keyword.directive"],
      [/0[xX][0-9a-fA-F]+/, "number.hex"],
      [/0[bB][01]+/, "number.binary"],
      [/#?-?\d+/, "number"],
      [/"([^"\\]|\\.)*"/, "string"],
      [/'([^'\\]|\\.)*'/, "string"],
      [/[a-zA-Z_][a-zA-Z0-9_]*/, {
        cases: {
          "@directives": "keyword.directive",
          "@instructions": "keyword",
          "@registers": "variable.predefined",
          "@default": "identifier",
        },
      }],
      [/[\[\](){},=:+\-!]/, "delimiter"],
    ],
    comment: [
      [/[^/*]+/, "comment"],
      [/\*\//, "comment", "@pop"],
      [/[/*]/, "comment"],
    ],
  },
});

// Lightweight JSON Monarch tokenizer without json.worker.js.
monaco.languages.register({
  id: "json",
  extensions: [".json", ".jsonc"],
  aliases: ["JSON", "json"],
});
monaco.languages.setLanguageConfiguration("json", {
  comments: { lineComment: "//", blockComment: ["/*", "*/"] },
  brackets: [["{", "}"], ["[", "]"]],
  autoClosingPairs: [
    { open: "{", close: "}" },
    { open: "[", close: "]" },
    { open: '"', close: '"' },
  ],
});
monaco.languages.setMonarchTokensProvider("json", {
  tokenizer: {
    root: [
      [/[ \t\r\n]+/, "white"],
      [/\/\/.*$/, "comment"],
      [/\/\*/, "comment", "@comment"],
      [/"(?:\\.|[^"\\])*"(?=\s*:)/, "type.identifier"],
      [/"(?:\\.|[^"\\])*"/, "string"],
      [/-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/, "number"],
      [/\b(?:true|false|null)\b/, "keyword"],
      [/[{}[\],:]/, "delimiter"],
    ],
    comment: [
      [/[^/*]+/, "comment"],
      [/\*\//, "comment", "@pop"],
      [/[/*]/, "comment"],
    ],
  },
});

// Register native Monaco context submenu "Add Watch Channel" (Debug mode + selection only).
const WatchChannelSubmenu = new MenuId("McuAddWatchChannel");
const whenDebugSelected = ContextKeyExpr.deserialize("mcuDebugActive && editorHasSelection");

MenuRegistry.appendMenuItem(MenuId.EditorContext, {
  submenu: WatchChannelSubmenu,
  title: "Add Watch Channel",
  group: "1_debug",
  order: 1,
  when: whenDebugSelected,
});

for (const [id, title, order, channel] of [
  ["mcu.addWatchChannel.w1", "Watch 1", 1, 1],
  ["mcu.addWatchChannel.w2", "Watch 2", 2, 2],
  ["mcu.addWatchChannel.both", "Watch 1 & Watch 2", 3, "both"],
]) {
  CommandsRegistry.registerCommand(id, () => {
    window.__mcuOnAddWatchChannel?.(channel);
  });
  MenuRegistry.appendMenuItem(WatchChannelSubmenu, {
    command: { id, title },
    order,
    when: whenDebugSelected,
  });
}

// Register "Add to Oscilloscope" (works offline without debug session).
CommandsRegistry.registerCommand("mcu.addToScope", () => {
  window.__mcuOnAddToScope?.();
});
MenuRegistry.appendMenuItem(MenuId.EditorContext, {
  command: { id: "mcu.addToScope", title: "添加到示波器 (Oscilloscope)" },
  group: "1_debug",
  order: 2,
  when: ContextKeyExpr.deserialize("editorHasSelection"),
});

window.monaco = monaco;
