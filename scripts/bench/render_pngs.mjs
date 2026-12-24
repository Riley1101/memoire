// PNGs of the release chart, light and dark, at 2×, for the GitHub release
// and posts (which can't show the SVGs).
//
//   python3 scripts/bench/release_charts.py
//   PLAYWRIGHT=/path/to/node_modules/playwright/index.mjs node scripts/bench/render_pngs.mjs

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = await import(process.env.PLAYWRIGHT ?? "playwright");
const dir = join(dirname(fileURLToPath(import.meta.url)), "../../docs/releases/images");
const charts = [["typing-per-key", 760, 430]];

const browser = await chromium.launch({ channel: process.env.SHOTS_CHANNEL ?? "chrome" });
for (const [name, width, height] of charts) {
  for (const scheme of ["light", "dark"]) {
    const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 2, colorScheme: scheme });
    await page.goto(`file://${dir}/${name}.svg`);
    const suffix = scheme === "dark" ? "-dark" : "";
    await page.screenshot({ path: `${dir}/${name}${suffix}.png`, omitBackground: true });
    await page.close();
  }
}
await browser.close();
