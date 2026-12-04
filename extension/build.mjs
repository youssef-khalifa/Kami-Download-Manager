// Bundles the background script and the popup, and copies the static files into dist/ (plan DP7).
// Load dist/ as an unpacked extension (Chrome, Edge) or a temporary add-on (Firefox).

import { build } from "esbuild";
import { cp, mkdir, rm } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const here = (path) => fileURLToPath(new URL(path, import.meta.url));
const dist = here("./dist/");

await rm(dist, { recursive: true, force: true });
await mkdir(dist, { recursive: true });

await build({
  entryPoints: { background: here("./src/background.ts"), popup: here("./src/popup-page.ts") },
  outdir: dist,
  bundle: true,
  format: "iife",
  target: ["chrome120", "edge120", "firefox140"],
  legalComments: "none",
  logLevel: "info",
});

for (const item of ["manifest.json", "_locales", "icons", "popup.html", "popup.css"]) {
  await cp(here(`./${item}`), here(`./dist/${item}`), { recursive: true });
}
