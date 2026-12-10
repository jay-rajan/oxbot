#!/usr/bin/env node
// End-to-end check of the phone app on real, connected phones, against the
// family each phone is paired with (its real cloud home).
//
// Android (every phone and tablet `adb` sees): launches the app, attaches
// to its page over Chrome DevTools (debug builds allow it), and drives it
// as a person would, by tapping and typing: it opens on its kept data, the
// home answers, a grocery is added, ticked and removed again (the only
// change it makes, undone), Records, Explore, Calendar and the bot list.
// A screenshot per step.
//
// iPhone (with `--ios <udid>`): launches the app and takes screenshots (its
// page can't be driven from here).
//
// Usage: node e2e/phone/phone-test.mjs [--app ai.laughtr.oxbot.test]
//          [--out <folder>] [--only <adb serial>] [--ios <udid>]
// Writes <out>/results.json and <out>/index.html (screenshots inside).

import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync, readFileSync, existsSync } from "node:fs";
import { join } from "node:path";
import { homedir } from "node:os";

const args = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, all) => (a.startsWith("--") ? [...acc, [a.slice(2), all[i + 1]?.startsWith("--") ? true : (all[i + 1] ?? true)]] : acc), []),
);
const APP = args.app || "ai.laughtr.oxbot.test";
const OUT = args.out || join(process.cwd(), `phone-test-${new Date().toISOString().replace(/[:.]/g, "-")}`);
const ADB = existsSync(join(homedir(), "Library/Android/sdk/platform-tools/adb")) ? join(homedir(), "Library/Android/sdk/platform-tools/adb") : "adb";
/** How long the home may take to wake and answer. */
const HOME_MS = 120_000;
mkdirSync(OUT, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const adb = (serial, ...a) => execFileSync(ADB, ["-s", serial, ...a], { encoding: "utf8", timeout: 20_000 }).trim();

function androidPhones() {
  const out = execFileSync(ADB, ["devices", "-l"], { encoding: "utf8" });
  return out
    .split("\n")
    .slice(1)
    .filter((l) => /\sdevice\s/.test(l))
    .map((l) => ({ serial: l.split(/\s+/)[0], model: (l.match(/model:(\S+)/) || [])[1] || "Android" }))
    .filter((p) => !args.only || p.serial === args.only);
}

/** A Chrome DevTools connection to the app's page. */
async function attach(serial) {
  let pid = "";
  for (let i = 0; i < 40 && !pid; i++) {
    pid = spawnSync(ADB, ["-s", serial, "shell", "pidof", APP], { encoding: "utf8" }).stdout.trim();
    if (!pid) await sleep(500);
  }
  if (!pid) throw new Error(`${APP} didn't start`);
  const socket = `webview_devtools_remote_${pid}`;
  for (let i = 0; i < 40; i++) {
    if (adb(serial, "shell", "cat", "/proc/net/unix").includes(socket)) break;
    await sleep(500);
  }
  const port = adb(serial, "forward", "tcp:0", `localabstract:${socket}`);
  let page;
  for (let i = 0; i < 40 && !page; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      page = list.find((p) => p.type === "page" && p.webSocketDebuggerUrl);
    } catch {
      // Not up yet.
    }
    if (!page) await sleep(500);
  }
  if (!page) throw new Error("no page to attach to (is it a debug build?)");
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((ok, fail) => {
    const t = setTimeout(() => fail(new Error("DevTools didn't answer in 15 s")), 15_000);
    ws.onopen = () => {
      clearTimeout(t);
      ok();
    };
    ws.onerror = () => {
      clearTimeout(t);
      fail(new Error("DevTools didn't connect"));
    };
  });
  let id = 0;
  const waiting = new Map();
  ws.onmessage = (e) => {
    const m = JSON.parse(String(e.data));
    if (m.id && waiting.has(m.id)) {
      waiting.get(m.id)(m);
      waiting.delete(m.id);
    }
  };
  // Each call answers within 20 s, or fails (a phone unplugged mid-run).
  const call = (method, params = {}) =>
    new Promise((ok, fail) => {
      const n = ++id;
      const t = setTimeout(() => {
        waiting.delete(n);
        fail(new Error(`${method}: no answer in 20 s (phone disconnected?)`));
      }, 20_000);
      waiting.set(n, (m) => {
        clearTimeout(t);
        if (m.error) fail(new Error(m.error.message));
        else ok(m.result);
      });
      ws.send(JSON.stringify({ id: n, method, params }));
    });
  ws.onclose = () => {
    for (const [n, done] of waiting) done({ id: n, error: { message: "the phone's page went away" } });
    waiting.clear();
  };
  const js = async (expr) => {
    const r = await call("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
    return r.result.value;
  };
  return {
    js,
    async waitFor(expr, ms, what) {
      const end = Date.now() + ms;
      let last;
      while (Date.now() < end) {
        try {
          last = await js(expr);
          if (last) return last;
        } catch {
          // The page may be reloading.
        }
        await sleep(400);
      }
      throw new Error(`waited ${Math.round(ms / 1000)} s for ${what}`);
    },
    async shot(file) {
      const r = await call("Page.captureScreenshot", { format: "png" });
      writeFileSync(file, Buffer.from(r.data, "base64"));
    },
    close: () => {
      ws.close();
      spawnSync(ADB, ["-s", serial, "forward", "--remove", `tcp:${port}`]);
    },
  };
}

// In the page: tap an element by id or selector (as a click), type into an input as React sees it.
const TAP = (sel) => `(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return false; el.click(); return true; })()`;
const TYPE = (sel, text) =>
  `(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return false; const set = Object.getOwnPropertyDescriptor(el.constructor.prototype, 'value').set; set.call(el, ${JSON.stringify(text)}); el.dispatchEvent(new Event('input', { bubbles: true })); return true; })()`;
const VISIBLE = (sel) => `(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return false; const r = el.getBoundingClientRect(); return r.width > 0 && r.height > 0; })()`;

async function testAndroid(phone) {
  const dir = join(OUT, phone.serial);
  mkdirSync(dir, { recursive: true });
  const steps = [];
  let page;
  const step = async (name, fn) => {
    const t = Date.now();
    const n = steps.length + 1;
    const rec = { n, name, ok: false, ms: 0, note: "", shot: "" };
    steps.push(rec);
    try {
      rec.note = (await fn()) || "";
      rec.ok = true;
    } catch (err) {
      rec.note = String(err.message || err);
    }
    rec.ms = Date.now() - t;
    if (page) {
      rec.shot = join(phone.serial, `${String(n).padStart(2, "0")}.png`);
      await page.shot(join(OUT, rec.shot)).catch(() => (rec.shot = ""));
    }
    console.log(`  ${rec.ok ? "✓" : "✗"} ${name}${rec.note ? ` — ${rec.note}` : ""} (${(rec.ms / 1000).toFixed(1)} s)`);
    return rec.ok;
  };

  console.log(`▶ ${phone.model} (${phone.serial})`);
  // Stays on while plugged in (put back at the end): a screen that goes
  // dark mid-run holds every step that needs the home.
  spawnSync(ADB, ["-s", phone.serial, "shell", "svc", "power", "stayon", "usb"]);
  // Fresh start: as someone opening it.
  spawnSync(ADB, ["-s", phone.serial, "shell", "am", "force-stop", APP]);
  spawnSync(ADB, ["-s", phone.serial, "shell", "input", "keyevent", "KEYCODE_WAKEUP"]);
  spawnSync(ADB, ["-s", phone.serial, "shell", "monkey", "-p", APP, "-c", "android.intent.category.LAUNCHER", "1"]);
  const launched = Date.now();

  const opened = await step("The app opens on its home screen of tiles", async () => {
    page = await attach(phone.serial);
    await page.waitFor(`!!document.querySelector('.dash .tiles') || !!document.querySelector('#choose:not([hidden])')`, 30_000, "the tiles or the first screen");
    if (await page.js(`!!document.querySelector('#choose:not([hidden])')`)) throw new Error("it's on the first screen: this phone isn't paired with a family");
    // A locked or dark screen hides the app: it holds what it sends until
    // it's on screen again, so every step that needs the home would wait.
    if (await page.js(`document.hidden`)) throw new Error("the phone's screen is off or locked: unlock it and run again");
    await page.waitFor(`document.getElementById('side')?.classList.contains('open')`, 10_000, "the tiles in front");
    return `${((Date.now() - launched) / 1000).toFixed(1)} s from launch`;
  });
  if (!opened) return { phone, steps };

  const onTiles = `document.getElementById('side')?.classList.contains('open')`;
  const back = async () => {
    await page.js(`[...document.querySelectorAll('button.menu')].find((b) => b.offsetParent)?.click()`);
    await page.waitFor(onTiles, 10_000, "the tiles again");
  };

  await step("It shows the family's data straight away, as tiles", async () => {
    const kept = await page.js(`(() => { try { const c = JSON.parse(localStorage.getItem('oxbotCache.v1') || 'null'); return c ? { bots: c.bots.order.length } : null; } catch { return null; } })()`);
    if (!kept) throw new Error("nothing kept yet (it fills once the home has answered; run again)");
    const homes = await page.js(`document.querySelectorAll('.tiles .tile.home').length`);
    const tiles = await page.js(`document.querySelectorAll('.tiles .tile').length`);
    if (homes < 1) throw new Error("no Home tiles");
    if (!(await page.js(`!!document.querySelector('#newBot')`))) throw new Error("no + for a new bot");
    return `${homes} Home tiles, ${tiles} tiles in all (${kept.bots} bots kept)`;
  });

  await step("Its plan shows beside the logo", async () => {
    return await page.waitFor(`(document.querySelector('.dash-plan')?.textContent || '').trim()`, 15_000, "the plan");
  });

  await step("Each Home tile shows today at a glance", async () => {
    const glances = await page.waitFor(`(() => { const t = [...document.querySelectorAll('.tiles .tile.home')].map((e) => (e.querySelector('.tile-big')?.textContent || '').trim()); return t.every(Boolean) && t.join(' · '); })()`, 20_000, "every Home tile's glance");
    return glances;
  });

  await step("Groceries opens from its tile", async () => {
    await page.js(TAP("#tile-groceries"));
    await page.waitFor(VISIBLE("#groceryAdd"), 10_000, "the grocery list and its +");
  });

  const item = `oxbot check ${new Date().toISOString().slice(11, 19)}`;
  const row = `[...document.querySelectorAll('li.grocery')].find((li) => li.querySelector('.grocery-name')?.textContent === ${JSON.stringify(item)})`;
  const added = await step("A grocery is added (the home wakes if asleep, and answers)", async () => {
    const t = Date.now();
    // The + opens a full page; "Just add as written" (Premium) or Add (the
    // Family Planner) puts it on as typed, without asking the bot.
    await page.js(TAP("#groceryAdd"));
    await page.waitFor(VISIBLE("#groceriesAddText"), 10_000, "the Add to Groceries page");
    await page.js(TYPE("#groceriesAddText", item));
    await page.js(`(document.querySelector('#groceriesAddPlain') || document.querySelector('#groceriesAddGo')).click()`);
    await page.waitFor(`!!${row}`, HOME_MS, `“${item}” on the list`);
    return `on the list after ${((Date.now() - t) / 1000).toFixed(1)} s`;
  });
  if (added) {
    await step("It's ticked off", async () => {
      await page.js(`${row}.querySelector('input[type=checkbox]').click()`);
      await page.waitFor(`${row}?.classList.contains('got')`, 30_000, "it ticked");
    });
    await step("It's removed again (nothing left behind)", async () => {
      await page.js(`${row}.querySelector('.grocery-x').click()`);
      await page.waitFor(`!${row}`, 30_000, "it gone");
    });
  }

  await step("The top-left ‹ goes back to the tiles", back);

  await step("Calendar opens from its tile, on its page", async () => {
    await page.js(TAP("#tile-calendar"));
    await page.waitFor(VISIBLE("#calendar"), 10_000, "the calendar");
    await back();
  });

  await step("Records opens from its tile, with its + to add a record", async () => {
    await page.js(TAP("#tile-notes"));
    await page.waitFor(VISIBLE("#addRecord"), 10_000, "Records and its Add button");
    const n = await page.js(`document.querySelectorAll('#notes li, #notes .note-row').length`);
    await back();
    return `${n} shown`;
  });

  await step("+ offers Bot templates or your own; the templates open, and close back to the tiles", async () => {
    await page.js(TAP("#newBot"));
    await page.waitFor(`!!document.querySelector('#addTemplates') && !!document.querySelector('#addOwn')`, 5_000, "the + menu");
    await page.js(TAP("#addTemplates"));
    const n = await page.waitFor(`document.querySelector('#exploreDlg')?.open && document.querySelectorAll('#exploreDlg li').length`, 30_000, "the templates");
    await page.js(`document.querySelector('#exploreDlg')?.dispatchEvent(new Event('cancel'))`);
    await page.waitFor(`!document.querySelector('#exploreDlg')?.open && ${onTiles}`, 5_000, "the templates to close, on the tiles");
    return `${n} templates`;
  });

  let bot = "";
  await step("A bot opens from its tile, on its page, with its message bar", async () => {
    bot = await page.js(`(() => { const t = [...document.querySelectorAll('.tiles .tile[data-bot].has-page')][0] || document.querySelector('.tiles .tile[data-bot]'); if (!t) return ''; t.click(); return t.dataset.bot; })()`);
    if (!bot) return "no bots to open";
    await page.waitFor(`!${onTiles}`, 10_000, "the bot open");
    await sleep(1200);
    const head = `(document.querySelector('.cal-head .head-avatar') || document.querySelector('.chat-head .head-avatar'))?.outerHTML.length || 0`;
    if (!(await page.js(head))) throw new Error("no bot icon in the header");
    const bar = await page.js(`!![...document.querySelectorAll('form.composer, #pageBar')].find((f) => f.offsetParent)`);
    if (!bar) throw new Error("no message bar");
    const box = await page.js(`([...document.querySelectorAll('#pageBarText, form.composer textarea, form.composer input[type=text]')].find((e) => e.offsetParent)?.placeholder || '')`);
    if (!/^Message /.test(box)) throw new Error(`the box says “${box}”, not “Message …”`);
    return `${bot} · “${box}”`;
  });

  await step("The microphone shows in the bot's bar (asked only when tapped)", async () => {
    if (!bot) return "no bot open";
    const shown = await page.js(`!!document.getElementById('pageMic')?.offsetParent || !!document.getElementById('phoneMic')?.offsetParent`);
    const state = await page.js(`window.oxbotDevice?.speech?.state?.()`).catch(() => null);
    if (!shown) throw new Error(`no microphone button (the phone says ${state ?? "nothing"})`);
    return `permission: ${state ?? "?"}`;
  });

  await step("Android's Back goes from a bot to the tiles", async () => {
    if (!bot) return "no bot open";
    spawnSync(ADB, ["-s", phone.serial, "shell", "input", "keyevent", "KEYCODE_BACK"]);
    await page.waitFor(onTiles, 10_000, "the tiles after Back");
  });

  await step("Settings opens from your initial, and closes back to the tiles", async () => {
    await page.js(TAP(".dash-me"));
    await page.waitFor(`!!document.querySelector('dialog[open]')`, 10_000, "Settings");
    await page.js(`document.querySelector('dialog[open]')?.dispatchEvent(new Event('cancel'))`);
    await page.waitFor(`!document.querySelector('dialog[open]') && ${onTiles}`, 10_000, "Settings closed, on the tiles");
  });

  await step("The tour walks through the tiles and ends on them", async () => {
    await page.js(`dispatchEvent(new Event('oxbot:tour'))`);
    await page.waitFor(`!!document.querySelector('.tour')`, 5_000, "the tour");
    const total = Number((await page.js(`(document.querySelector('.tour-count')?.textContent || '').split('of')[1]`)) || 0);
    const missed = [];
    for (let i = 1; i < total; i += 1) {
      await page.js(TAP("#tourNext"));
      await sleep(500);
      const pointed = await page.js(`!!document.querySelector('.tour-hole')`);
      if (!pointed) missed.push(i + 1);
    }
    await page.js(TAP("#tourNext"));
    await page.waitFor(`!document.querySelector('.tour') && ${onTiles}`, 5_000, "the tour closed, on the tiles");
    if (missed.length) throw new Error(`step ${missed.join(", ")} pointed at nothing`);
    return `${total} steps`;
  });

  if (bot) {
    await step("A notification tap opens its bot (the app running)", async () => {
      spawnSync(ADB, ["-s", phone.serial, "shell", "am", "start", "-n", `${APP}/dev.oxbot.gate.MainActivity`, "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-f", "0x20000000", "--es", "bot", bot, "--es", "kind", "result"]);
      await page.waitFor(`!${onTiles} && document.querySelector('.chat-head, .cal-head')?.textContent?.length > 0`, 15_000, "the bot open");
      const now = await page.js(`(document.querySelector('[data-bot].bot-item[aria-current=true]') || {}).dataset?.bot || ''`);
      return now ? `opened ${now}` : `opened`;
    });

    page?.close();
    page = null;
    await step("A notification tap opens its bot from a closed app (no freeze)", async () => {
      spawnSync(ADB, ["-s", phone.serial, "shell", "am", "force-stop", APP]);
      spawnSync(ADB, ["-s", phone.serial, "logcat", "-c"]);
      spawnSync(ADB, ["-s", phone.serial, "shell", "am", "start", "-n", `${APP}/dev.oxbot.gate.MainActivity`, "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-f", "0x14000000", "--es", "bot", bot, "--es", "kind", "result"]);
      await sleep(1500);
      // What a notification arriving during startup did: open it again.
      spawnSync(ADB, ["-s", phone.serial, "shell", "am", "start", "-n", `${APP}/dev.oxbot.gate.MainActivity`, "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-f", "0x20000000", "--es", "bot", bot, "--es", "kind", "result"]);
      page = await attach(phone.serial);
      await page.waitFor(`!!document.querySelector('.dash .tiles')`, 30_000, "the app up");
      await sleep(4000);
      const anr = spawnSync(ADB, ["-s", phone.serial, "logcat", "-d"], { encoding: "utf8", maxBuffer: 1e8 }).stdout.match(/ANR in [^\n]*oxbot[^\n]*/);
      if (anr) throw new Error(anr[0]);
      const open = await page.js(`!document.getElementById('side')?.classList.contains('open')`);
      if (!open) throw new Error("it opened on the tiles, not the bot");
      return "opened the bot, no freeze";
    });
  }

  page?.close();
  spawnSync(ADB, ["-s", phone.serial, "shell", "svc", "power", "stayon", "false"]);
  return { phone, steps };
}

async function testIphone(udid) {
  const dir = join(OUT, udid);
  mkdirSync(dir, { recursive: true });
  const steps = [];
  console.log(`▶ iPhone (${udid})`);
  const rec = (name, ok, note, shot = "") => {
    steps.push({ n: steps.length + 1, name, ok, ms: 0, note, shot });
    console.log(`  ${ok ? "✓" : "✗"} ${name}${note ? ` — ${note}` : ""}`);
  };
  const launch = spawnSync("xcrun", ["devicectl", "device", "process", "launch", "--terminate-existing", "--device", udid, APP], { encoding: "utf8" });
  rec("The app launches", launch.status === 0, launch.status === 0 ? "" : (launch.stderr || launch.stdout).trim().split("\n").pop());
  for (const [i, wait] of [[1, 3000], [2, 15000]]) {
    await sleep(wait);
    const file = join(udid, `${String(i).padStart(2, "0")}.png`);
    // devicectl needs no developer disk image; idevicescreenshot is the fallback.
    let s = spawnSync("xcrun", ["devicectl", "device", "capture", "screenshot", "--device", udid, "--destination", join(OUT, file)], { encoding: "utf8" });
    if (s.status !== 0) s = spawnSync("idevicescreenshot", ["-u", udid, join(OUT, file)], { encoding: "utf8" });
    rec(i === 1 ? "Screenshot right after opening" : "Screenshot once the home had time to answer", s.status === 0, s.status === 0 ? "" : (s.stderr || s.stdout).trim().split("\n").pop(), s.status === 0 ? file : "");
  }
  return { phone: { serial: udid, model: "iPhone" }, steps };
}

function report(results) {
  writeFileSync(join(OUT, "results.json"), JSON.stringify(results, null, 2));
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
  const img = (f) => (f && existsSync(join(OUT, f)) ? `data:image/png;base64,${readFileSync(join(OUT, f)).toString("base64")}` : "");
  const all = results.flatMap((r) => r.steps);
  const bad = all.filter((s) => !s.ok).length;
  const html = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Phone check</title>
<style>body{font:15px/1.5 system-ui,sans-serif;margin:0;padding:24px;max-width:1100px;margin:auto;color:#1a1a1a;background:#fafaf8}h1{margin:0 0 4px}.v{font-size:18px;margin:0 0 24px}.ok{color:#1a7f37}.bad{color:#c62828}
section{margin:0 0 32px}h2{font-size:17px;margin:0 0 8px}ol{list-style:none;padding:0;display:grid;grid-template-columns:repeat(auto-fill,minmax(220px,1fr));gap:12px}
li{background:#fff;border:1px solid #e4e4e0;border-radius:10px;padding:10px}li img{width:100%;border-radius:6px;border:1px solid #eee;margin-top:6px}.n{font-size:13px;color:#666}
@media (prefers-color-scheme:dark){body{background:#151515;color:#eee}li{background:#1f1f1f;border-color:#333}.n{color:#aaa}}</style>
<h1>Phone check</h1><p class="v ${bad ? "bad" : "ok"}">${bad ? `${bad} step${bad > 1 ? "s" : ""} failed` : "Everything passed"} · ${all.length} steps on ${results.length} device${results.length > 1 ? "s" : ""} · app ${esc(APP)} · ${new Date().toLocaleString()}</p>
${results
  .map(
    (r) => `<section><h2>${esc(r.phone.model)} <span class="n">${esc(r.phone.serial)}</span></h2><ol>${r.steps
      .map((s) => `<li><b class="${s.ok ? "ok" : "bad"}">${s.ok ? "✓" : "✗"}</b> ${esc(s.name)}<div class="n">${esc(s.note)}${s.ms ? ` · ${(s.ms / 1000).toFixed(1)} s` : ""}</div>${img(s.shot) ? `<img alt="" src="${img(s.shot)}">` : ""}</li>`)
      .join("")}</ol></section>`,
  )
  .join("")}`;
  writeFileSync(join(OUT, "index.html"), html);
  return bad;
}

const results = [];
for (const phone of androidPhones()) {
  try {
    results.push(await testAndroid(phone));
  } catch (err) {
    console.log(`  ✗ stopped: ${err.message}`);
    results.push({ phone, steps: [{ n: 1, name: "The check ran", ok: false, ms: 0, note: String(err.message), shot: "" }] });
  }
}
if (args.ios && args.ios !== true) results.push(await testIphone(args.ios));
const bad = report(results);
console.log(`\n${bad ? `${bad} failed` : "all passed"} — ${join(OUT, "index.html")}`);
process.exit(bad ? 1 : 0);
