import esbuild from "esbuild";
import { mkdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const outDir = resolve(here, "../crates/cli/ui/vendor/monaco");
mkdirSync(outDir, { recursive: true });

await esbuild.build({
  entryPoints: [resolve(here, "monaco-entry.js")],
  outfile: resolve(outDir, "monaco.bundle.js"),
  bundle: true,
  minify: true,
  format: "iife",
  target: ["es2022"],
  loader: { ".ttf": "file" },
  publicPath: "/vendor/monaco/",
  assetNames: "[name]",
  logLevel: "info",
});

await esbuild.build({
  entryPoints: [resolve(here, "node_modules/monaco-editor/esm/vs/editor/editor.worker.js")],
  outfile: resolve(outDir, "editor.worker.js"),
  bundle: true,
  minify: true,
  format: "iife",
  target: ["es2022"],
  logLevel: "info",
});
