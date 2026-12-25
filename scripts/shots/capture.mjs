// Screenshots of the app for the README and the website: the web build
// (crates/web) in Chrome, with the demo library in ./library, captured with
// Playwright in light and dark and written as WebP at 1800 px and 900 px.
//
// They go into the website's public/assets/shots/ (memoire-web beside this
// repo), or into SHOTS_OUT. The full-size ones the README shows are also
// written to docs/images/shots/.
//
//   crates/web/build.sh /tmp/shots/site/write
//   PLAYWRIGHT=/path/to/node_modules/playwright/index.mjs \
//     node scripts/shots/capture.mjs /tmp/shots/site [only-this-shot]
//
// Each shot gets a fresh browser profile: the library and its history are
// written into IndexedDB and the settings into localStorage before the app
// starts, so every run gives the same pictures.

import { createServer } from "node:http";
import { mkdir, readFile, readdir, writeFile } from "node:fs/promises";
import { join, relative, extname, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = await import(process.env.PLAYWRIGHT ?? "playwright");

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../..");
const site = process.argv[2] ?? "/tmp/shots/site";
const only = process.argv[3];
const out = process.env.SHOTS_OUT ?? join(root, "../memoire-web/public/assets/shots");
const readmeOut = join(root, "docs/images/shots");
const README_SHOTS = ["style-paper", "inspector", "palette", "library", "codex", "history"];

// 1440 × 900 CSS pixels at 1.25×: 1800 × 1125, the old shots' size.
const VIEWPORT = { width: 1440, height: 900 };
const SCALE = 1.25;

const BOOK = "The Salt Atlas";
const CHAPTER = `${BOOK}/Part One — Low Water/The Map That Moved.md`;
const SCREENPLAY = `${BOOK}/The Map Room.md`;

// --- the library ------------------------------------------------------------

async function walk(dir) {
  const found = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) found.push({ path, folder: true }, ...(await walk(path)));
    else if (entry.name.endsWith(".md")) found.push({ path, folder: false });
  }
  return found;
}

const DAY = 24 * 60 * 60 * 1000;
// The latest edit, 9:40 in the evening (yesterday's, if that's still to
// come), so bylines and history read like a writing day whenever this runs.
const now = (() => {
  const evening = new Date();
  evening.setHours(21, 40, 0, 0);
  const at = evening.getTime();
  return at > Date.now() ? at - DAY : at;
})();

/** When each writing was last touched, so home and the lists read well. */
function modified(name) {
  if (name === CHAPTER) return now - 20 * 60 * 1000;
  if (name.includes("Greyhaven at Dusk")) return now - 3 * 60 * 60 * 1000;
  if (name.includes("Morning, Fog")) return now - DAY;
  if (name.includes("Ledger")) return now - 2 * DAY;
  return now - 4 * DAY - name.length * 60 * 1000;
}

/** A branching history for the opening chapter, written over five days. */
function history(text) {
  const [, front, body] = text.match(/^(---\n[\s\S]*?\n---\n\n)([\s\S]*)$/);
  const parts = body.split("\n---\n");
  const opening = parts[0].replace(/^> .*\n\n/, "");
  const firstLines = opening.split("\n\n").slice(0, 3).join("\n\n") + "\n";
  const versions = [
    // 0: the first morning's paragraph.
    { text: "The sandbank had moved again.\n", parent: null, at: now - 5 * DAY },
    { text: firstLines, parent: 0, at: now - 5 * DAY + 2 * 60 * 60 * 1000 },
    { text: opening, parent: 1, at: now - 4 * DAY },
    // 3: a try at another opening, kept on its own branch.
    {
      text: "The Drowned Mile was not where Ada had left it.\n\n" + opening.split("\n\n").slice(1).join("\n\n"),
      parent: 2,
      at: now - 3 * DAY,
    },
    // 4–6: back on the first opening, the Guild and the tide.
    { text: opening + "\n---\n" + parts[1], parent: 2, at: now - 2 * DAY },
    { text: parts.slice(0, 3).join("\n---\n"), parent: 4, at: now - DAY },
    { text: front + body, parent: 5, at: now - 25 * 60 * 1000 },
  ];
  const nodes = versions.map((v, i) => ({
    data: { full: v.text },
    parent: v.parent,
    children: versions.flatMap((c, j) => (c.parent === i ? [j] : [])),
    created_at: v.at,
    // As memoire-core's `preview_of`: the first line after the front matter.
    preview: (v.text.replace(/^---\n[\s\S]*?\n---\n/, "").split("\n").map((l) => l.trim()).find(Boolean) ?? "").slice(0, 64),
  }));
  return { nodes, current: nodes.length - 1 };
}

async function diskRecords() {
  const lib = join(here, "library");
  const records = [
    { path: "/library", text: null, modified: now },
    { path: "/history", text: null, modified: now },
  ];
  let chapterText;
  for (const { path, folder } of await walk(lib)) {
    const name = relative(lib, path);
    if (folder) {
      records.push({ path: `/library/${name}`, text: null, modified: now - 6 * DAY });
      continue;
    }
    const text = await readFile(path, "utf8");
    if (name === CHAPTER) chapterText = text;
    records.push({ path: `/library/${name}`, text, modified: modified(name) });
  }
  const id = "5a17a71a5d0c4e0e9d1f3a6b8c2e4f70";
  records.push(
    { path: "/history/index.json", text: JSON.stringify({ [CHAPTER]: id }), modified: now },
    { path: `/history/${id}.json`, text: JSON.stringify(history(chapterText)), modified: now },
  );
  return records;
}

// --- settings ---------------------------------------------------------------

function day(offset) {
  const d = new Date(now - offset * DAY);
  return d.toISOString().slice(0, 10);
}

function settings({ theme, flavour, libraryOpen }) {
  const log = {};
  [612, 1140, 0, 830, 1520, 940, 1280].forEach((words, i) => (log[day(i)] = words));
  return {
    theme,
    styleFlavour: flavour,
    themePalette: "default",
    libraryOpen: String(libraryOpen),
    lastWriting: CHAPTER,
    writing: JSON.stringify({
      // The book's names would all be squiggled.
      spellcheck: false,
      dailyGoal: 1000,
      projectGoals: { [BOOK]: 90000 },
      log,
    }),
    sidebar: JSON.stringify({
      folds: { [BOOK]: true, [`${BOOK}/Part One — Low Water`]: true },
      bindersHidden: false,
      favouritesHidden: false,
      favourites: [
        { path: CHAPTER, folder: false },
        { path: "Field Notes/Morning, Fog.md", folder: false },
      ],
    }),
    binderColours: JSON.stringify({ [BOOK]: "teal", "Field Notes": "accent" }),
  };
}

// --- the shots --------------------------------------------------------------

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Each shot: its file name, the settings it starts with, and what to do. */
const SHOTS = [
  {
    name: "style-screenplay",
    run: async (page) => {
      await page.evaluate((name) => window.memoire.openWriting(name), SCREENPLAY);
      await sleep(600);
    },
  },
  ...["paper", "default", "minimal", "technical"].map((flavour) => ({
    name: `style-${flavour}`,
    flavour,
    run: async (page) => openChapter(page),
  })),
  {
    name: "inspector",
    run: async (page) => {
      await openChapter(page);
      await page.keyboard.press("Meta+Shift+O");
    },
  },
  {
    name: "palette",
    run: async (page) => {
      await openChapter(page);
      await page.keyboard.press("Meta+K");
      await sleep(300);
      await page.keyboard.type("the", { delay: 60 });
    },
  },
  {
    name: "library",
    libraryOpen: true,
    run: async () => {},
  },
  {
    name: "codex",
    run: async (page) => {
      // From a writing, the codex opens on its binder's entries.
      await openChapter(page);
      await page.keyboard.press("Meta+K");
      await sleep(300);
      await page.keyboard.type("codex", { delay: 60 });
      await sleep(300);
      await page.keyboard.press("Enter");
    },
  },
  {
    name: "history",
    run: async (page) => {
      await openChapter(page);
      await page.keyboard.press("Meta+Alt+Shift+H");
    },
  },
];

async function openChapter(page) {
  await page.evaluate((name) => window.memoire.openWriting(name), CHAPTER);
  await sleep(600);
}

const PAGE = `<!doctype html>
<html><head><meta charset="utf-8"><title>Memoire</title>
<style>html,body{margin:0;height:100%;overflow:hidden}#app{position:fixed;inset:0}</style>
</head><body><div id="app"></div>
<script type="module">
import init, { start, openWriting } from "/write/memoire_web.js";
await window.seeded;
await init();
await start(document.getElementById("app"));
window.memoire = { openWriting };
window.ready = true;
</script></body></html>`;

function serve() {
  const types = { ".js": "text/javascript", ".wasm": "application/wasm", ".html": "text/html" };
  const server = createServer(async (req, res) => {
    const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
    if (path === "/") {
      res.writeHead(200, { "content-type": "text/html" });
      return res.end(PAGE);
    }
    try {
      const body = await readFile(join(site, path));
      res.writeHead(200, { "content-type": types[extname(path)] ?? "application/octet-stream" });
      res.end(body);
    } catch {
      res.writeHead(404);
      res.end();
    }
  });
  return new Promise((resolve) => server.listen(0, () => resolve(server)));
}

/** Runs in the page before anything else: the disk into IndexedDB, the settings into localStorage. */
function seed({ records, values }) {
  localStorage.setItem("memoire:settings", JSON.stringify(values));
  window.seeded = new Promise((resolve, reject) => {
    const request = indexedDB.open("memoire", 1);
    request.onupgradeneeded = () => request.result.createObjectStore("disk");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result;
      const tx = db.transaction("disk", "readwrite");
      const store = tx.objectStore("disk");
      const encode = new TextEncoder();
      for (const r of records) {
        store.put({ bytes: r.text === null ? null : encode.encode(r.text), modified: r.modified }, r.path);
      }
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => reject(tx.error);
    };
  });
}

/** PNG → WebP at full size and at 900 px wide, encoded by the browser. */
async function toWebp(browser, png) {
  const page = await browser.newPage();
  const encoded = await page.evaluate(async (data) => {
    const img = new Image();
    img.src = `data:image/png;base64,${data}`;
    await img.decode();
    const at = (width) => {
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = Math.round((img.height * width) / img.width);
      const ctx = canvas.getContext("2d");
      ctx.imageSmoothingQuality = "high";
      ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
      return canvas.toDataURL("image/webp", 0.9).split(",")[1];
    };
    return [at(img.width), at(900)];
  }, png.toString("base64"));
  await page.close();
  return encoded.map((b64) => Buffer.from(b64, "base64"));
}

await mkdir(out, { recursive: true });
const server = await serve();
const url = `http://localhost:${server.address().port}/`;
const browser = await chromium.launch({
  channel: process.env.SHOTS_CHANNEL ?? "chrome",
  headless: process.env.SHOTS_HEADED ? false : true,
  args: ["--enable-unsafe-webgpu", "--hide-scrollbars"],
});
const records = await diskRecords();

for (const shot of SHOTS.filter((s) => !only || s.name === only)) {
  for (const theme of ["light", "dark"]) {
    const context = await browser.newContext({
      viewport: VIEWPORT,
      deviceScaleFactor: SCALE,
      colorScheme: theme,
    });
    const values = settings({
      theme,
      flavour: shot.flavour ?? "paper",
      libraryOpen: shot.libraryOpen ?? false,
    });
    await context.addInitScript(seed, { records, values });
    const page = await context.newPage();
    page.on("pageerror", (e) => console.error(`  page error: ${e.message}`));
    await page.goto(url);
    await page.waitForFunction(() => window.ready === true, null, { timeout: 60_000 });
    await sleep(1500);
    await shot.run(page);
    await sleep(1200);
    const png = await page.screenshot();
    const [full, small] = await toWebp(browser, png);
    await writeFile(join(out, `${shot.name}-${theme}.webp`), full);
    await writeFile(join(out, `${shot.name}-${theme}-900.webp`), small);
    if (README_SHOTS.includes(shot.name)) {
      await writeFile(join(readmeOut, `${shot.name}-${theme}.webp`), full);
    }
    console.log(`${shot.name}-${theme}.webp`);
    await context.close();
  }
}

await browser.close();
server.close();
