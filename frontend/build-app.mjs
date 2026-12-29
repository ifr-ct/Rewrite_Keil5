import esbuild from "esbuild";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

await esbuild.build({
  entryPoints: [resolve(here, "src/main.ts")],
  outfile: resolve(here, "../crates/cli/ui/app.js"),
  bundle: true,
  minify: false,
  format: "iife",
  target: ["es2022"],
  logLevel: "info",
});
