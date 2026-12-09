#!/usr/bin/env node
// App Store / Play screenshots of the seeded app (`oxbot-e2e preview`), in
// headless Chrome at the stores' sizes: iPhone 6.3" (1206×2622, what App Store Connect asks for first) and iPad 13"
// (2048×2732). Sample data only, never a real family's.
//
// Usage: target/debug/oxbot-e2e preview   (in another terminal), then
//        node e2e/phone/store-shots.mjs [--url http://127.0.0.1:5199/] [--out target/store/shots]
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync, mkdtempSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

const args = Object.fromEntries(process.argv.slice(2).reduce((a, x, i, all) => (x.startsWith("--") ? [...a, [x.slice(2), all[i + 1]]] : a), []));
const URL = args.url || "http://127.0.0.1:5199/";
const OUT = args.out || "target/store/shots";
const CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const DEVICES = [
  { name: "iphone-6.3", width: 402, height: 874, scale: 3, mobile: true },
  { name: "ipad-13", width: 1024, height: 1366, scale: 2, mobile: true, across: 3 },
];
// Phones and tablets open on the home screen of tiles; every other picture
// is a view opened from its tile (the page is reloaded in between, which
// lands on the tiles again).
const SCREENS = [
  { name: "0-tiles" },
  { name: "1-calendar", tap: "#tile-calendar" },
  { name: "2-meals", tap: "#tile-meals" },
  { name: "3-groceries", tap: "#tile-groceries" },
  { name: "4-records", tap: "#tile-notes" },
];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
mkdirSync(OUT, { recursive: true });

const port = 9300 + Math.floor(Math.random() * 500);
const chrome = spawn(CHROME, ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${mkdtempSync(join(tmpdir(), "shots-"))}`, "--hide-scrollbars", "about:blank"], { stdio: "ignore" });
let page;
for (let i = 0; i < 50 && !page; i++) {
  try {
    page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((p) => p.type === "page");
  } catch {}
  if (!page) await sleep(200);
}
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((ok) => (ws.onopen = ok));
let id = 0;
const waiting = new Map();
ws.onmessage = (e) => {
  const m = JSON.parse(String(e.data));
  if (m.id && waiting.has(m.id)) waiting.get(m.id)(m), waiting.delete(m.id);
};
const call = (method, params = {}) => new Promise((ok) => { const n = ++id; waiting.set(n, (m) => ok(m.result)); ws.send(JSON.stringify({ id: n, method, params })); });
const js = async (expression) => (await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true }))?.result?.value;

for (const d of DEVICES) {
  // Tiles across (Settings → General → Look), kept in the page's storage.
  await call("Page.navigate", { url: URL });
  await sleep(1500);
  await js(`localStorage.setItem("oxbot.tilesAcross", "${d.across || 2}")`);
  await call("Emulation.setDeviceMetricsOverride", { width: d.width, height: d.height, deviceScaleFactor: d.scale, mobile: d.mobile });
  await call("Emulation.setTouchEmulationEnabled", { enabled: true });
  for (const s of SCREENS) {
    await call("Page.navigate", { url: URL });
    // Wait for the tiles (the app opens on them once the home answers).
    // In a browser it can open on the last view instead: its ‹ goes to the tiles.
    for (let i = 0; i < 40 && !(await js("!!document.querySelector('#side.open .tiles .tile')")); i++) {
      await js("document.querySelector('.to-bots')?.click()");
      await sleep(250);
    }
    await sleep(1500);
    // No tour or toasts in the pictures.
    await js("localStorage.removeItem('oxbotTourDue'); document.querySelector('.tour-skip, [data-tour-skip]')?.click()");
    if (s.tap) await js(`document.querySelector(${JSON.stringify(s.tap)})?.click()`);
    if (s.js) await js(s.js);
    await js("document.querySelector('#toast') && (document.querySelector('#toast').hidden = true)");
    await sleep(2500);
    const shot = await call("Page.captureScreenshot", { format: "png" });
    const file = join(OUT, `${d.name}-${s.name}.png`);
    writeFileSync(file, Buffer.from(shot.data, "base64"));
    console.log(file);
  }
}
ws.close();
chrome.kill();
