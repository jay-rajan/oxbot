import { randomBytes, randomUUID } from "node:crypto";
import { mkdir, realpath, writeFile, readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { basename, dirname, resolve } from "node:path";
import { launchNative } from "./runtime.mjs";
import { workspaceFile } from "./files.mjs";
import { names } from "./tool-specs.mjs";
import { toDevtools } from "./snapshot.mjs";

// A page that changed under a tool: a new document loaded mid-call.
const PAGE_CHANGED = /Execution context was destroyed|navigated|frame was detached|Target page, context or browser has been closed by navigation/i;
// Tools that only read the page: safe to run again once it has loaded.
const READS = new Set(["take_snapshot", "take_screenshot", "list_pages", "wait_for"]);
const factsSource = await readFile(
  new URL("./element-facts.js", import.meta.url),
  "utf8",
);
const factsFunction = new Function(
  "element",
  `return (${factsSource}).call(element)`,
);
const interactive = new Set([
  "button",
  "link",
  "textbox",
  "searchbox",
  "combobox",
  "checkbox",
  "radio",
  "option",
  "switch",
  "menuitem",
  "tab",
]);
// Checked by a click: a styled one is often covered by its own drawing.
const toggles = new Set(["checkbox", "radio", "switch", "menuitemcheckbox", "menuitemradio"]);
/// The longest the page may take to settle after a click or key press,
/// for its network and then for its content.
const SETTLE_MS = 2000;
/// Keys a person may press on a sign-in page from their device.
const SIGN_IN_KEYS = new Set(["Enter", "Tab", "Backspace", "Escape", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"]);
/// read_sites: the most sites at once, and how much of each comes back.
const MAX_SITES = 5;
const MAX_SITE_TEXT = 4000;
const MAX_SITE_LINKS = 30;
/// A site as one name: its host without "www.".
const siteName = (host) => host.toLowerCase().replace(/^www\./, "");
const clean = (value) =>
  String(value ?? "")
    .replace(/[\r\n\u2028\u2029]/g, " ")
    .slice(0, 2000);
// Must match oxbot-core's hub/elements.rs SNAPSHOT_TOOLS.
// The largest file save_file keeps.
const MAX_SAVE = 50 * 1024 * 1024;
const SNAPSHOT_RESULTS = new Set([
  "take_snapshot",
  "wait_for",
  "click",
  "drag",
  "fill",
  "fill_form",
  "hover",
  "press_key",
  "upload_file",
]);
const unavailable =
  "This operation is unavailable while you are using the browser";
// Bytes a request sends, estimated like the Chrome guard did: address,
// headers and body (a bigger body counts as this much).
const MAX_POST_DATA = 65536;
const requestBytes = (request) => {
  let bytes = request.url().length + request.method().length;
  for (const [key, value] of Object.entries(request.headers()))
    bytes += key.length + String(value).length + 4;
  const body = request.postDataBuffer();
  return bytes + Math.min(body ? body.length : 0, MAX_POST_DATA);
};
// The names an element goes by now, read from the element itself: its
// label, its shown text and all its text. (Asking the browser for the
// element's own aria snapshot would reset the page's element ids, and the
// click that follows would find nothing.)
const liveNames = (locator) =>
  locator
    .evaluate((e) => {
      const byIds = (e.getAttribute("aria-labelledby") || "")
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent || "")
        .join(" ");
      return [
        e.getAttribute("aria-label") || "",
        byIds,
        e.innerText || "",
        Array.from(e.labels || [], (label) => label.textContent || "").join(" "),
        e.textContent || "",
        e.getAttribute("title") || "",
        e.getAttribute("alt") || "",
        e.getAttribute("placeholder") || "",
      ];
    }, undefined, { timeout: 1000 })
    .catch(() => null);
// Spacing, quotes and case set aside.
const looseName = (text) =>
  String(text ?? "").toLowerCase().replace(/[\s"'\u2018\u2019\u201c\u201d\u2026]+/g, " ").trim();
// Whether an element still goes by the name the snapshot gave it: the
// same, or (for long run-together names, like an email row's subject and
// preview) one holding the start of the other.
const namedAs = (snapshotName, names) => {
  const want = looseName(snapshotName);
  if (!want) return true;
  return names.some((raw) => {
    const have = looseName(raw);
    if (!have) return false;
    if (have === want) return true;
    // A page may run cells' text together ("SuMoTu" for "Su Mo Tu").
    if (have.replace(/ /g, "") === want.replace(/ /g, "")) return true;
    const head = (text) => text.slice(0, 30);
    return (want.length >= 12 && have.includes(head(want))) || (have.length >= 12 && want.includes(head(have)));
  });
};
// What a page that loaded but failed says.
const ERROR_PAGE =
  /\boops\b|something went wrong|(an|there (is|was) an?) error|error occurred|page not found|page (isn't|is not|is no longer) available|no longer available|(page|content) (doesn't|does not|could not be|couldn't be) (exist|found)|\b404\b/i;
const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

export class Adapter {
  static async start(options, onEvent = () => {}) {
    const runtime = await launchNative(options);
    const adapter = new Adapter(runtime, options, onEvent);
    // The startup tab may be the private launcher: bots get a page of their own.
    if (adapter.pages.size === 0) adapter.track(await runtime.newPage());
    return adapter;
  }
  constructor(runtime, options, onEvent = () => {}) {
    this.onEvent = onEvent;
    this.runtime = runtime;
    this.context = runtime.context;
    this.options = options;
    this.paused = false;
    this.pages = new Map();
    this.ids = new WeakMap();
    this.loading = new WeakMap();
    this.refs = new Map();
    this.nextPage = 1;
    this.nextUid = 1;
    this.focusRef = undefined;
    this.generation = randomBytes(8).toString("hex");
    this.resetNote = true;
    this.signInPages = [];
    this.active = undefined;
    this.downloads = undefined;
    this.workspace = undefined;
    this.dialog = undefined;
    this.closing = false;
    for (const page of this.context.pages()) this.track(page);
    this.context.on("page", (page) => this.track(page));
    // Site activity for Settings -> Activity. Nothing is counted while the
    // person has the browser, and no headers, bodies or cookies leave Node:
    // only the address (the hub keeps just its site) and byte counts.
    this.context.on("request", (request) => {
      const tab = this.tabOf(request);
      if (tab === undefined) return;
      let top = false;
      try {
        top =
          request.isNavigationRequest() &&
          request.frame() === request.frame().page().mainFrame();
      } catch {}
      this.onEvent({
        event: "net",
        kind: "request",
        tab,
        url: request.url().slice(0, 2000),
        top,
        redirect: !!request.redirectedFrom(),
        up: requestBytes(request),
      });
    });
    this.context.on("requestfinished", async (request) => {
      const tab = this.tabOf(request);
      if (tab === undefined) return;
      const sizes = await request.sizes().catch(() => undefined);
      if (!sizes) return;
      this.onEvent({
        event: "net",
        kind: "received",
        tab,
        bytes: Math.max(0, sizes.responseBodySize + sizes.responseHeadersSize),
      });
    });
  }
  tabOf(request) {
    if (this.paused || this.closing) return undefined;
    try {
      const id = this.ids.get(request.frame().page());
      return id === undefined ? undefined : String(id);
    } catch {
      // Service-worker requests belong to no tab.
      return undefined;
    }
  }
  track(page) {
    if (page === this.runtime.launcher) return undefined;
    if (this.ids.has(page)) return this.ids.get(page);
    const id = this.nextPage++;
    this.ids.set(page, id);
    this.pages.set(id, page);
    this.active ??= id;
    // A page opened during a sign-in (a "Sign in with Google" pop-up) is
    // part of it: the person sees and uses it from their device too.
    if (this.paused && !this.signInPages.includes(page)) this.signInPages.push(page);
    // Requests still loading, so a click's page is read once they're done.
    const loading = new Set();
    this.loading.set(page, loading);
    page.on("request", (request) => loading.add(request));
    page.on("requestfinished", (request) => loading.delete(request));
    page.on("requestfailed", (request) => loading.delete(request));
    page.on("framenavigated", (frame) => {
      if (frame !== page.mainFrame()) return;
      this.invalidate(page);
      // Where the tab landed (after redirects, or an in-app move): a bot
      // may put a link on its page only once it has opened it.
      if (!this.paused && !this.closing) {
        const url = frame.url().slice(0, 2000);
        this.onEvent({ event: "net", kind: "landed", tab: String(id), url });
        void this.checkLanded(page, id, url);
      }
    });
    page.on("close", () => {
      this.invalidate(page);
      this.pages.delete(id);
      this.onEvent({ event: "net", kind: "gone", tab: String(id) });
      // The person closed the sign-in page(s): the sign-in is over, as
      // closing Chrome's sign-in window was.
      const at = this.signInPages.indexOf(page);
      if (at >= 0) {
        this.signInPages.splice(at, 1);
        if (this.paused && !this.closing && this.signInPages.length === 0)
          void this.endSignIn().then(() => this.onEvent({ event: "resumed" }));
      }
      if (this.active === id) this.active = this.pages.keys().next().value;
    });
    page.on("dialog", (dialog) => {
      this.dialog = dialog;
    });
    page.on("download", async (download) => {
      if (this.paused || !this.downloads) {
        await download.cancel().catch(() => {});
        return;
      }
      const name =
        basename(download.suggestedFilename()).replace(
          /[^\p{L}\p{N}._-]/gu,
          "_",
        ) || "download";
      try {
        const file = await workspaceFile(
          this.workspace,
          resolve(this.downloads, `${randomUUID()}-${name}`),
        );
        await download.saveAs(file);
      } catch {
        await download.cancel().catch(() => {});
      }
    });
    return id;
  }
  invalidate(page) {
    for (const [uid, entry] of this.refs)
      if (entry.page === page) this.refs.delete(uid);
  }
  available() {
    if (this.paused) throw new Error(unavailable);
  }
  // The tab showing `url`, else the one in use, as the Chrome guard picked:
  // callers check the address the browser reports, never the one asked for.
  page(url) {
    const page =
      (url && Array.from(this.pages.values()).find((p) => p.url() === url)) ||
      this.pages.get(this.active);
    if (!page || page.isClosed())
      throw new Error("The page is no longer open; take a fresh snapshot");
    return page;
  }
  async pagesText() {
    const rows = [];
    for (const [id, page] of this.pages)
      rows.push(
        `${id}: ${clean(await page.title().catch(() => ""))} (${clean(page.url())})${id === this.active ? " [selected]" : ""}`,
      );
    return `## Pages\n${rows.join("\n")}`;
  }
  // A page that loaded but shows an error ("Oops, there is an error",
  // "Something went wrong", "Page not found") isn't one a bot may link:
  // once it settles, its title, headings and opening text are read.
  async checkLanded(page, id, url) {
    await this.settle(page);
    if (page.isClosed() || page.url().slice(0, 2000) !== url) return;
    const shown = await page
      .evaluate(() =>
        [
          document.title,
          ...Array.from(document.querySelectorAll("h1, h2, [role=alert]"), (e) => e.innerText),
          (document.body?.innerText ?? "").slice(0, 400),
        ].join("\n"),
      )
      .catch(() => "");
    if (ERROR_PAGE.test(shown))
      this.onEvent({ event: "net", kind: "error_page", tab: String(id), url });
  }
  // After a click or a key press, waits for the page to settle: its
  // network quiet, then its content unchanged for 3/4 of a second (a
  // booking calendar fills in after the click). At most SETTLE_MS each,
  // so a busy page still answers.
  async settle(page = this.pages.get(this.active)) {
    if (!page || page.isClosed()) return;
    const loading = this.loading.get(page) ?? new Set();
    // Pages that never stop loading (ads, live chat) still answer.
    const deadline = Date.now() + SETTLE_MS;
    while (loading.size > 0 && Date.now() < deadline)
      await page.waitForTimeout(100).catch(() => {});
    const quiet = Date.now() + SETTLE_MS;
    let last = -1,
      still = 0;
    while (Date.now() < quiet) {
      const size = await page
        .evaluate(() => document.body?.innerHTML.length ?? 0)
        .catch(() => -1);
      if (size > 0 && size === last && loading.size === 0) {
        if (++still >= 3) return;
      } else still = 0;
      last = size;
      await page.waitForTimeout(250).catch(() => {});
    }
  }
  async snapshot() {
    this.available();
    const page = this.page();
    // Playwright's AI snapshot has browser-managed aria references,
    // including frame references. No page-writable uid attributes are used.
    const aria = await page.ariaSnapshot({ mode: "ai" });
    const { lines, refs } = toDevtools(aria, {
      title: await page.title(),
      url: page.url(),
      uid: (n) => (n === "root" ? `${this.generation}_root` : `${this.generation}_${this.nextUid++}`),
    });
    // A password box's text never leaves the browser: the snapshot may
    // show what's typed in it, so it's blanked out (each text box's type is
    // asked of the browser itself, never read from the page's own text).
    const secret = new Set();
    for (const { uid, ref, role } of refs) {
      if (role !== "textbox") continue;
      const type = await page
        .locator(`aria-ref=${ref}`)
        .getAttribute("type", { timeout: 1000 })
        .catch(() => "password");
      if ((type ?? "").toLowerCase() === "password") secret.add(uid);
      // A box the person filled from their device during a sign-in (a
      // code, their email): what they typed stays theirs too.
      else if (
        this.filledForPerson &&
        (await page
          .locator(`aria-ref=${ref}`)
          .getAttribute("data-oxbot-secret", { timeout: 1000 })
          .catch(() => "1")) !== null
      )
        secret.add(uid);
    }
    if (secret.size)
      for (let i = 0; i < lines.length; i++) {
        const uid = /uid=(\S+)/.exec(lines[i])?.[1];
        if (uid && secret.has(uid))
          lines[i] = lines[i].replace(/ value="(?:[^"\\]|\\.)*"/, ' value="(hidden)"');
      }
    for (const { uid, ref, role, name } of refs) {
      // Facts are read when the element is first used, not here: a big
      // page has hundreds of controls and one page call each.
      const entry = { page, ref, role, name, interactive: interactive.has(role) };
      if (entry.interactive && this.focusRef?.page === page && this.focusRef.ref === ref)
        this.focusUid = uid;
      this.refs.set(uid, entry);
    }
    if (this.refs.size > 20000) {
      const keys = Array.from(this.refs.keys());
      for (const key of keys.slice(0, this.refs.size - 20000))
        this.refs.delete(key);
    }
    return `${await this.pagesText()}\n## Latest page snapshot\n${lines.join("\n")}`;
  }
  // `anyRole`: a click or hover may aim at anything the snapshot named
  // (sites make headings, cards and pictures clickable); typing needs a
  // field.
  async element(uid, { anyRole = false } = {}) {
    const entry = this.refs.get(uid);
    if (!entry || entry.page !== this.page())
      throw new Error("Stale element uid; take a fresh snapshot");
    // Asked of this element itself, the same way the snapshot named it:
    // looking it up by role and exact name fails on sites whose names hold
    // quotes or long run-together text (every Gmail row).
    const checked = entry.page.locator(`aria-ref=${entry.ref}`);
    if ((await checked.count()) !== 1)
      throw new Error("The element changed; take a fresh snapshot");
    const names = await liveNames(checked);
    if (names && !namedAs(entry.name, names))
      throw new Error("The element changed; take a fresh snapshot");
    if (!entry.interactive && !anyRole)
      throw new Error("Use an interactive element from a fresh snapshot");
    // The facts at first use; a later use must find them unchanged.
    const facts = await checked.evaluate(factsFunction);
    if (entry.facts === undefined) entry.facts = facts;
    else if (JSON.stringify(facts) !== JSON.stringify(entry.facts))
      throw new Error("The form changed; take a fresh snapshot before acting");
    return checked;
  }
  // A checkbox, radio or switch. A styled one is often covered by its own
  // drawing, which Playwright won't click through: then click where it
  // is, as a person would, and if that didn't change it, click the
  // element itself.
  async toggle(locator) {
    try {
      await locator.click({ timeout: 4000 });
      return;
    } catch (error) {
      if (!/Timeout|intercepts pointer events|not visible|outside of the viewport/.test(String(error?.message)))
        throw error;
    }
    const before = await locator.isChecked().catch(() => undefined);
    await locator.click({ force: true, timeout: 4000 }).catch(() => {});
    const after = await locator.isChecked().catch(() => undefined);
    if (before === undefined || before === after)
      await locator.evaluate((element) => element.click());
  }
  async fill(uid, value) {
    const locator = await this.element(uid);
    const type = await locator.getAttribute("type");
    const autocomplete = await locator.getAttribute("autocomplete");
    if (
      type === "password" ||
      /^(?:cc-|one-time-code)/i.test(autocomplete ?? "")
    )
      throw new Error(
        "Use the sign-in handoff for passwords, codes, and payment details",
      );
    this.focusRef = this.refs.get(uid);
    this.focusUid = uid;
    if (await locator.evaluate((e) => e.tagName.toLowerCase() === "select"))
      await locator.selectOption({ label: value });
    else await locator.fill(value);
  }
  async tool(name, args, workspace) {
    this.available();
    if (!names.has(name)) throw new Error("Unsupported browser tool");
    if (!this.workspace || (await realpath(workspace)) !== (await realpath(this.workspace)))
      throw new Error(
        "This tool session does not own the active bot workspace",
      );
    try {
      return await this.runTool(name, args);
    } catch (error) {
      // A new page loaded while the tool was reading this one (a click that
      // navigates, a site that reloads itself): "Execution context was
      // destroyed". Once it has loaded, a read is tried again; an action
      // already happened (doing it again could click twice), so the bot is
      // told to look afresh.
      if (!PAGE_CHANGED.test(String(error?.message))) throw error;
      await this.settle().catch(() => {});
      if (READS.has(name)) return await this.runTool(name, args);
      return "The page changed after that (a new page loaded): take a fresh snapshot.";
    }
  }
  async runTool(name, args) {
    const page = this.page();
    switch (name) {
      case "navigate_page": {
        const type = args.type ?? "url";
        if (type === "url") {
          const url = new URL(args.url);
          if (
            !["http:", "https:", "about:"].includes(url.protocol) ||
            (url.protocol === "about:" && url.href !== "about:blank")
          )
            throw new Error("Only web URLs and about:blank are allowed");
          await page.goto(url.href, { waitUntil: "domcontentloaded" });
        } else if (type === "back")
          await page.goBack({ waitUntil: "domcontentloaded" });
        else if (type === "forward")
          await page.goForward({ waitUntil: "domcontentloaded" });
        else if (type === "reload")
          await page.reload({ waitUntil: "domcontentloaded" });
        else throw new Error("Unknown navigation type");
        break;
      }
      case "new_page": {
        const url = new URL(args.url);
        if (!["http:", "https:"].includes(url.protocol))
          throw new Error("Only web URLs are allowed");
        const next = await this.runtime.newPage();
        this.active = this.track(next);
        await this.closeOldPages();
        await next.goto(url.href, { waitUntil: "domcontentloaded" });
        break;
      }
      case "save_file":
        return { text: await this.saveFile(args.url) };
      case "read_sites": {
        const urls = Array.isArray(args.urls) ? args.urls : [];
        if (!urls.length || urls.length > MAX_SITES)
          throw new Error(`Give 1 to ${MAX_SITES} addresses`);
        const parsed = urls.map((u) => new URL(String(u)));
        if (parsed.some((u) => !["http:", "https:"].includes(u.protocol)))
          throw new Error("Only web URLs are allowed");
        const sites = new Set(parsed.map((u) => siteName(u.hostname)));
        if (sites.size < parsed.length)
          throw new Error(
            "Give each site once: read_sites reads different sites side by side. Open more pages of one site one at a time.",
          );
        const read = await Promise.all(parsed.map((url) => this.readSite(url)));
        return {
          text: `${await this.pagesText()}\n## ${read.length} sites, read side by side (their tabs are closed; open the one you want with new_page)\n\n${read.join("\n\n")}`,
        };
      }
      case "select_page":
        if (!this.pages.has(args.pageId)) throw new Error("No such page");
        this.active = args.pageId;
        break;
      case "close_page": {
        const target = this.pages.get(args.pageId);
        if (!target) throw new Error("No such page");
        if (this.pages.size === 1) this.track(await this.runtime.newPage());
        await target.close();
        break;
      }
      case "list_pages":
        return { text: await this.pagesText() };
      case "take_snapshot":
        break;
      case "click": {
        const locator = await this.element(args.uid, { anyRole: true });
        const entry = this.refs.get(args.uid);
        this.focusRef = entry;
        this.focusUid = args.uid;
        if (args.dblClick) await locator.dblclick();
        else if (toggles.has(entry.role)) await this.toggle(locator);
        else await locator.click();
        await this.settle();
        break;
      }
      case "hover":
        await (await this.element(args.uid, { anyRole: true })).hover();
        break;
      case "fill":
        await this.fill(args.uid, args.value);
        break;
      case "fill_form":
        for (const element of args.elements)
          await this.fill(element.uid, element.value);
        break;
      case "type_text":
        throw new Error(
          "Use fill with a fresh input uid; typing into an unknown focus is refused",
        );
      case "press_key":
        if (!this.focusUid)
          throw new Error(
            "Fill or click the intended control before pressing a key",
          );
        const target = await this.element(this.focusUid);
        if ((await target.getAttribute("type")) === "password")
          throw new Error("Use the sign-in handoff for secret fields");
        await target.press(args.key);
        await this.settle();
        break;
      case "drag":
        await (
          await this.element(args.from_uid)
        ).dragTo(await this.element(args.to_uid));
        break;
      case "upload_file": {
        const paths = args.filePaths ?? [args.filePath];
        if (!paths.length || paths.some((p) => typeof p !== "string"))
          throw new Error("Missing upload file");
        const safe = await Promise.all(
          paths.map((file) =>
            workspaceFile(this.workspace, file, { existing: true }),
          ),
        );
        await (await this.element(args.uid)).setInputFiles(safe);
        break;
      }
      case "handle_dialog":
        if (!this.dialog) throw new Error("No dialog is open");
        if (args.action === "accept") await this.dialog.accept(args.promptText);
        else await this.dialog.dismiss();
        this.dialog = undefined;
        break;
      case "wait_for":
        await page.waitForFunction(
          (texts) =>
            texts.some((text) =>
              (document.body?.innerText ?? "").includes(text),
            ),
          args.text,
          { timeout: Math.min(Math.max(args.timeout ?? 10000, 1), 30000) },
        );
        break;
      case "take_screenshot": {
        const image = await page.screenshot({
          fullPage: args.fullPage ?? false,
        });
        if (args.filePath)
          await writeFile(
            await workspaceFile(this.workspace, args.filePath),
            image,
          );
        return {
          text: await this.pagesText(),
          image: image.toString("base64"),
        };
      }
    }
    // Only the tools whose results carry a snapshot in chrome-devtools-mcp
    // (oxbot-core's SNAPSHOT_TOOLS) carry one here: the hub learns element
    // names from exactly those, so a uid seen anywhere else would reach an
    // approval card unnamed. Navigation answers with the page list.
    const result = SNAPSHOT_RESULTS.has(name)
      ? await this.snapshot()
      : `${await this.pagesText()}\nTake a snapshot to see the page.`;
    const prefix = this.resetNote
      ? "Note: the browser was restarted or reconnected\n"
      : "";
    this.resetNote = false;
    return { text: prefix + result };
  }
  // save_file: one file from the web, fetched as this browser would (its
  // cookies, its proxy), into the bot's downloads folder under a readable
  // name ("worksheet.pdf", then "worksheet (2).pdf"). Web pages are refused.
  async saveFile(address) {
    if (!this.downloads) throw new Error("There's no downloads folder right now");
    const url = new URL(String(address ?? ""));
    if (!["http:", "https:"].includes(url.protocol))
      throw new Error("Only web addresses (http or https) are allowed");
    const response = await this.context.request.get(url.href, {
      timeout: 60000,
      maxRedirects: 5,
    });
    if (!response.ok())
      throw new Error(`The site answered ${response.status()}: nothing was saved`);
    const headers = response.headers();
    const type = (headers["content-type"] ?? "").split(";")[0].trim().toLowerCase();
    if (type === "text/html" || type === "application/xhtml+xml")
      throw new Error(
        "That address is a web page, not a file: open it and use the file's own link (often ending in .pdf)",
      );
    const body = await response.body();
    if (body.length > MAX_SAVE)
      throw new Error(`That file is ${Math.round(body.length / 1048576)} MB; files up to 50 MB are saved`);
    const given = /filename\*?=(?:UTF-8'')?"?([^";]+)"?/i.exec(headers["content-disposition"] ?? "")?.[1];
    let name = basename(decodeURIComponent(given ?? url.pathname.split("/").pop() ?? ""))
      .replace(/[^\p{L}\p{N} ._()-]/gu, "_")
      .replace(/^[.\s]+/, "")
      .slice(-120);
    const ext = { "application/pdf": ".pdf", "image/png": ".png", "image/jpeg": ".jpg" }[type];
    if (!name) name = "download";
    if (ext && !name.toLowerCase().endsWith(ext)) name += ext;
    const dot = name.lastIndexOf(".");
    const [stem, tail] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
    for (let n = 1; n < 1000; n++) {
      const pick = n === 1 ? name : `${stem} (${n})${tail}`;
      const file = await workspaceFile(this.workspace, resolve(this.downloads, pick));
      try {
        await writeFile(file, body, { flag: "wx", mode: 0o600 });
      } catch (error) {
        if (error.code === "EEXIST") continue;
        throw error;
      }
      const kb = Math.max(1, Math.round(body.length / 1024));
      // Where it is on the Mac, as the person would find it in Finder.
      const home = homedir();
      const onMac = file.startsWith(`${home}/`) ? `~${file.slice(home.length)}` : file;
      return `Saved ${pick} (${kb} KB${type ? `, ${type}` : ""}) in your folder: downloads/${pick}. On the home computer it's at ${onMac}. Tell the person that full path for each file you save.`;
    }
    throw new Error("Too many files with that name");
  }
  // One site of read_sites, in a tab of its own: loaded, settled, read
  // (its title, text and links), and closed. A site that fails says why.
  async readSite(url) {
    let page;
    try {
      page = await this.runtime.newPage();
      this.track(page);
      await page.goto(url.href, { waitUntil: "domcontentloaded", timeout: 20000 });
      await this.settle(page);
      const got = await page.evaluate(
        ([maxText, maxLinks]) => {
          const text = (document.body?.innerText ?? "")
            .split("\n")
            .map((line) => line.replace(/\s+/g, " ").trim())
            .filter(Boolean)
            .join("\n");
          const links = [];
          const seen = new Set();
          for (const a of document.querySelectorAll("a[href]")) {
            const name = (a.innerText || a.getAttribute("aria-label") || "")
              .replace(/\s+/g, " ")
              .trim();
            if (!name || !/^https?:/.test(a.href) || seen.has(a.href)) continue;
            seen.add(a.href);
            links.push(`- ${name.slice(0, 80)}: ${a.href}`);
            if (links.length >= maxLinks) break;
          }
          return {
            title: document.title,
            url: location.href,
            text: text.length > maxText ? `${text.slice(0, maxText)}…` : text,
            links,
          };
        },
        [MAX_SITE_TEXT, MAX_SITE_LINKS],
      );
      const links = got.links.length ? `\nLinks:\n${got.links.join("\n")}` : "";
      return `### ${clean(got.title)} (${clean(got.url)})\n${got.text}${links}`;
    } catch (error) {
      return `### ${clean(url.href)}\nCouldn't read it: ${clean(error?.message ?? error)}`;
    } finally {
      await page?.close().catch(() => {});
    }
  }
  // A bot keeps at most MAX_PAGES tabs: the oldest it isn't on closes
  // (page ids grow, so the smallest are the oldest).
  async closeOldPages() {
    const MAX_PAGES = 3;
    const old = [...this.pages.entries()].filter(
      ([id, page]) => id !== this.active && !this.signInPages.includes(page),
    );
    while (this.pages.size > MAX_PAGES && old.length) {
      const [, page] = old.shift();
      await page.close().catch(() => {});
    }
  }
  signInPage() {
    const open = this.signInPages.filter((page) => !page.isClosed());
    const page = open.at(-1);
    if (!this.paused || !page) throw new Error("No sign-in is open");
    return page;
  }
  // The sign-in page at a phone's width (most sites then show their mobile
  // layout, easy to tap on a phone), or back at the size it had before: the
  // desktop site. A page never made narrow is left as it is, so the Mac's
  // own window keeps following its size.
  async signInView(page, desktop) {
    const PHONE = { width: 390, height: 760 };
    if (desktop) {
      if (!page.oxbotDesktopSize) return;
      await page.setViewportSize(page.oxbotDesktopSize);
      page.oxbotDesktopSize = undefined;
      return;
    }
    if (page.oxbotDesktopSize) return;
    const [width, height] = await page.evaluate(() => [innerWidth, innerHeight]);
    page.oxbotDesktopSize = { width: width || 1280, height: height || 800 };
    await page.setViewportSize(PHONE);
  }
  // Back to automation: what bots read before is stale.
  async endSignIn() {
    this.refs.clear();
    this.resetNote = true;
    await this.runtime.minimize().catch(() => {});
    this.paused = false;
  }
  async admin(method, params = {}) {
    if (method === "ping") return true;
    if (method === "shutdown") {
      this.closing = true;
      await this.runtime.close();
      return true;
    }
    if (method === "open_window") {
      // Already open (the Mac opened it, then the person tapped Sign in on
      // their phone): the same window, not another tab brought forward.
      const open = this.signInPages.filter((page) => !page.isClosed());
      if (this.paused && open.length) return true;
      // The bot's own page, already on the site (its sign-in carried on
      // after the bot clicked something): the sign-in goes on there,
      // as it is, instead of loading the start again.
      const here = params.here ? this.pages.get(this.active) : undefined;
      this.paused = true;
      this.refs.clear();
      if (here && !here.isClosed()) {
        this.signInPages = [here];
        this.signInWaysTried = new Set();
        this.signInUrl = here.url();
        this.signInStart = params.url;
        if (!here.oxbotSignInWatch) {
          here.oxbotSignInWatch = true;
          here.on("framenavigated", (frame) => {
            if (this.paused && frame === here.mainFrame()) this.signInUrl = here.url();
          });
        }
        await this.runtime.showForUser();
        await here.bringToFront().catch(() => {});
        return true;
      }
      const page = await this.runtime.newPage();
      this.signInWaysTried = new Set();
      // (track counts it as a sign-in page already, as paused.)
      this.track(page);
      if (!this.signInPages.includes(page)) this.signInPages.push(page);
      // Where the sign-in ends up (gmail.com ends on mail.google.com): the
      // site whose cookies hold it, asked for once the window has closed.
      this.signInUrl = params.url;
      this.signInStart = params.url;
      page.on("framenavigated", (frame) => {
        if (frame === page.mainFrame()) this.signInUrl = page.url();
      });
      await this.runtime.showForUser();
      await page.bringToFront();
      await page
        .goto(params.url, { waitUntil: "domcontentloaded" })
        .catch(() => {});
      return true;
    }
    // The sign-in page the person is on (the newest still open), for a
    // device that can't see the window: its picture, and their input.
    // `full`: the whole page (a Next below the fold included) and what's
    // on it to answer: its boxes, choices, main button and heading. Else
    // the screen as it is, to tap on.
    if (method === "signin_frame") {
      const step = await toSignInForm(this, this.signInPage(), await signInStep(this.signInPage()));
      const page = this.signInPage();
      if (params.full) {
        const shot = await fullShot(page, step.button?.id);
        return { ...shot, url: page.url(), full: true, ...stepOut(step) };
      }
      const size = await page.evaluate(() => [innerWidth, innerHeight]);
      const image = await page.screenshot({ type: "jpeg", quality: 55, scale: "css" });
      return {
        image: image.toString("base64"),
        width: size[0],
        height: size[1],
        url: page.url(),
        ...stepOut(step),
      };
    }
    // Whether the sign-in page still asks for something: its boxes and
    // choices, and where it is, without a picture (oxbot checks after each
    // answer whether the person is signed in).
    if (method === "signin_state") {
      const page = this.signInPage();
      const settle = Number(params.settle_ms) || 0;
      if (settle > 0) await page.waitForLoadState("networkidle", { timeout: settle }).catch(() => {});
      const step = await toSignInForm(this, page, await signInStep(page));
      return { url: this.signInPage().url(), ...stepOut(step) };
    }
    if (method === "signin_last_url") return this.signInUrl ?? null;
    if (method === "signin_input") {
      const page = this.signInPage();
      const input = params.input ?? {};
      switch (input.kind) {
        case "tap":
          await page.mouse.click(Number(input.x), Number(input.y));
          break;
        // A tap on the whole-page picture (signin_frame with full), in the
        // page's own pixels from its top: scrolled there, then tapped. A
        // box tapped this way has focus, so the next step's form has it.
        case "tap_page": {
          const x = Number(input.x) || 0;
          const y = Number(input.y) || 0;
          const top = await page.evaluate((y) => {
            scrollTo(0, Math.max(0, y - innerHeight / 2));
            return scrollY;
          }, y);
          await page.mouse.click(x, y - top);
          break;
        }
        case "text":
          await page.keyboard.type(String(input.text ?? "").slice(0, 500));
          break;
        case "key":
          if (!SIGN_IN_KEYS.has(input.key)) throw new Error("That key isn't sent");
          await page.keyboard.press(input.key);
          break;
        case "scroll":
          await page.mouse.wheel(0, Number(input.dy) || 0);
          break;
        case "view":
          await this.signInView(page, input.desktop === true);
          break;
        // A sign-in box the device shows as its own field (see
        // signInFields): filled, ticked, or its form sent. What's typed goes
        // into the page only: nothing keeps or logs it.
        case "fill":
          this.filledForPerson = true;
          await fillField(page, input.field, String(input.text ?? "").slice(0, 500));
          break;
        case "check":
          await checkField(page, input.field, input.on === true);
          break;
        case "submit":
          await submitField(page, input.field);
          break;
        // One of the page's choices (a button, or a radio and then its
        // form's main button if there's no other way on).
        case "press":
          await pressField(page, input.field);
          break;
        case "restart": {
          // Back to the start: the first sign-in page stays (its size too),
          // the pop-ups it opened close, and it loads the sign-in again.
          const open = this.signInPages.filter((p) => !p.isClosed());
          const [first, ...rest] = open;
          for (const p of rest) await p.close().catch(() => {});
          this.signInPages = first ? [first] : [];
          if (first && this.signInStart) {
            await first.bringToFront().catch(() => {});
            await first.goto(this.signInStart, { waitUntil: "domcontentloaded" }).catch(() => {});
          }
          break;
        }
        default:
          throw new Error("Unknown input");
      }
      return true;
    }
    if (method === "close_window") {
      let pages = this.signInPages;
      const last = pages.filter((page) => !page.isClosed()).at(-1);
      if (last) this.signInUrl = last.url();
      this.signInPages = [];
      // `keep`: the sign-in isn't clearly over, so its page stays as the
      // bot's page (it looks, and clicks on, from there).
      if (params.keep && last) {
        pages = pages.filter((page) => page !== last);
        const id = this.ids.get(last);
        if (id !== undefined) this.active = id;
      }
      // "I'm signed in" often comes right after the person submitted the
      // form, while the site is still logging them in (a few redirects that
      // set the sign-in cookies). Closing the page then would cut that off,
      // so each page first gets to go quiet (or 8 seconds).
      await Promise.all(
        pages
          .filter((page) => !page.isClosed())
          .map((page) =>
            page.waitForLoadState("networkidle", { timeout: 8000 }).catch(() => {}),
          ),
      );
      for (const page of pages) {
        if (this.pages.size === 1) this.track(await this.runtime.newPage());
        await page.close().catch(() => {});
      }
      await this.endSignIn();
      return true;
    }
    // Whether a sign-in has got through shows in its cookies: oxbot reads
    // them (to compare, never kept) while the person is still at it.
    if (method === "cookies") return this.context.cookies();
    this.available();
    switch (method) {
      case "downloads": {
        await mkdir(params.dir, { recursive: true, mode: 0o700 });
        this.downloads = await realpath(params.dir);
        this.workspace = resolve(dirname(params.dir));
        return true;
      }
      case "reset_tabs": {
        const old = [...this.pages.values()],
          next = await this.runtime.newPage();
        this.active = this.track(next);
        for (const page of old) await page.close().catch(() => {});
        this.refs.clear();
        this.resetNote = true;
        return true;
      }
      case "page_url":
        return this.page(params.page_url).url();
      case "screenshot":
        return (await this.page(params.page_url).screenshot()).toString(
          "base64",
        );
      // The page a bot ended its turn on, for the person to see in chat: a
      // small JPEG of what's on screen, its address and title. Web pages
      // only (nothing for a blank or internal page).
      case "page_shot": {
        let page;
        try {
          page = this.page();
        } catch {
          return null;
        }
        const url = page.url();
        if (!/^https?:/.test(url)) return null;
        const image = await page.screenshot({ type: "jpeg", quality: 60, scale: "css" });
        return {
          image: image.toString("base64"),
          url,
          title: await page.title().catch(() => ""),
        };
      }
      case "inspect":
        return this.page(params.page_url).evaluate(params.expression);
      case "describe": {
        const page = this.page(params.page_url);
        const locator = page.getByRole(params.role, {
          name: params.name,
          exact: true,
        });
        const result = [];
        const count = Math.min(await locator.count(), 8);
        for (let i = 0; i < count; i++)
          result.push(
            await locator
              .nth(i)
              .evaluate(
                new Function(
                  "element",
                  `return (${params.function}).call(element)`,
                ),
              ),
          );
        return result;
      }
      case "uid_check": {
        // The element a uid names, as the browser's own snapshot recorded
        // it: gone (the page changed or another tab is in use), or its
        // role and name and whether the live page still shows it so.
        const entry = this.refs.get(params.uid);
        if (!entry || entry.page.isClosed() || entry.page !== this.page())
          return { live: false };
        // Asked of this element itself (not looked up by name, which a
        // page's quotes and run-together text break): whether it's
        // visible, and the role and name the browser gives it now.
        const loc = entry.page.locator(`aria-ref=${entry.ref}`);
        if ((await loc.count().catch(() => 0)) !== 1)
          return { live: true, role: entry.role, name: entry.name ?? "", shown: false };
        const visible = await loc.isVisible().catch(() => false);
        // The element is the one the snapshot named (its id is tied to it);
        // its name is checked against what it shows now.
        const names = (await liveNames(loc)) ?? [];
        let name;
        if (entry.name) name = namedAs(entry.name, names) ? entry.name : (names.find((n) => n.trim()) ?? "").replace(/\s+/g, " ").trim().slice(0, 160);
        // No name of its own (a list's cell, as in Gmail): its label or text.
        else name = (names[0] || names[2] || names[3] || "").replace(/\s+/g, " ").trim().slice(0, 160);
        return { live: true, role: entry.role, name, shown: visible };
      }
      case "count_named":
        return this.page(params.page_url)
          .getByRole(params.role, { name: params.name, exact: true })
          .count();
      case "add_cookies": {
        // Firefox silently drops a cookie that expires more than 400 days
        // out (the cookie lifetime cap), so a longer one is shortened.
        const latest = Math.floor(Date.now() / 1000) + 399 * 24 * 3600;
        const key = (c) => `${c.name}\u0000${c.domain}\u0000${c.path ?? "/"}`;
        const wanted = new Set();
        await this.context.addCookies(
          params.cookies.map((cookie) => {
            const clean = { ...cookie };
            delete clean.sourcePort;
            delete clean.sourceScheme;
            delete clean.priority;
            delete clean.session;
            delete clean.size;
            delete clean.partitionKey;
            if (typeof clean.expires === "number" && clean.expires > latest)
              clean.expires = latest;
            wanted.add(key(clean));
            return clean;
          }),
        );
        // How many the browser kept.
        return (await this.context.cookies()).filter((c) => wanted.has(key(c)))
          .length;
      }
      case "sign_out_site": {
        // The site and its subdomains: cookies, then what its open pages
        // stored. Other sites stay signed in.
        const site = String(params.site ?? "").toLowerCase();
        if (!/^[a-z0-9.-]+$/.test(site) || !site.includes("."))
          throw new Error("Not a site name");
        const ofSite = (host) => {
          host = host.replace(/^\./, "");
          return host === site || host.endsWith(`.${site}`);
        };
        const gone = (await this.context.cookies()).filter((c) =>
          ofSite(c.domain),
        );
        await this.context.clearCookies({
          domain: new RegExp(`(^|\\.)${escapeRegExp(site)}$`),
        });
        for (const page of this.pages.values()) {
          let host = "";
          try {
            host = new URL(page.url()).hostname;
          } catch {}
          if (!ofSite(host)) continue;
          await page
            .evaluate(async () => {
              localStorage.clear();
              sessionStorage.clear();
              for (const db of (await indexedDB.databases?.()) ?? [])
                if (db.name) indexedDB.deleteDatabase(db.name);
              if (globalThis.caches)
                for (const key of await caches.keys()) await caches.delete(key);
            })
            .catch(() => {});
        }
        return gone.length;
      }
      case "tool":
        return this.tool(params.name, params.args ?? {}, params.workspace);
      default:
        throw new Error("Unsupported browser administration command");
    }
  }
}

// What a sign-in page asks for (in every frame), for a device to answer
// with its own form: the boxes (email or username, password, a code, other
// boxes of the same form such as a client card number, and the site's
// "remember me"), the choices (a radio list, or buttons such as "Text me"
// and "Email me"), the form's main button ("Next") and the page's heading.
// Never a box's value: only whether it has something in it. Each one is
// marked (data-oxbot-field) so the device's answer finds it; ids are
// frame:mark.
// Never a sign-in choice, whatever it's near: page furniture, help, and
// ways around signing in.
const JUNK = /\bpromo|\bslide\b|carousel|^skip to|\bhelp\b|\bfaq\b|contact us|download|app store|google play|get the app|mobile app|\breset\b|forgot|trouble|unlock|expired|\?$|^menu$|\bsearch\b|cookie|privacy|\bterms\b|^(info|visibility|show|hide)$/i;
const SIGNUP_WORDS = /\b(sign[\s-]?up|register|create (an |your )?account|get started|subscribe|newsletter|join (now|free|us))\b/i;
const SIGNIN_WORDS = /\b(sign[\s-]?(in|on)|log[\s-]?(in|on)|login)\b/i;

export async function signInStep(page) {
  const fields = [];
  const choices = [];
  let button = null;
  let heading = "";
  const candidates = [];
  let pageText = "";
  let signOut = false;
  const frames = page.frames();
  for (let f = 0; f < frames.length; f++) {
    const found = await frames[f]
      .evaluate(() => {
        const shown = (el) => {
          const r = el.getBoundingClientRect();
          const st = getComputedStyle(el);
          return r.width > 4 && r.height > 4 && st.visibility !== "hidden" && st.display !== "none" && !el.disabled;
        };
        const tidy = (t, n = 60) => String(t || "").replace(/\s+/g, " ").trim().slice(0, n);
        // Inputs, also inside web components' open shadow roots.
        const deepAll = (sel, root = document, out = []) => {
          for (const el of root.querySelectorAll(sel)) out.push(el);
          for (const host of root.querySelectorAll("*")) if (host.shadowRoot) deepAll(sel, host.shadowRoot, out);
          return out;
        };
        const labelledBy = (el) =>
          (el.getAttribute("aria-labelledby") || "")
            .split(/\s+/)
            .map((id) => id && el.getRootNode().getElementById?.(id)?.innerText)
            .filter(Boolean)
            .join(" ");
        // "mfaCode", "sms_code", "auth-code" read as words.
        const split = (t) => String(t || "").replace(/([a-z])([A-Z])/g, "$1 $2").replace(/[_\-.]+/g, " ");
        const words = (el) =>
          [el.labels?.[0]?.innerText, labelledBy(el), el.getAttribute("aria-label"), el.placeholder, el.title, el.getAttribute("autocomplete"), split(el.name), split(el.id)]
            .filter(Boolean)
            .join(" ")
            .toLowerCase();
        // The text just before a box with no label of its own.
        const near = (el) => {
          for (let p = el, i = 0; p && i < 3; p = p.parentElement, i++) {
            const prev = p.previousElementSibling;
            if (prev && tidy(prev.innerText)) return tidy(prev.innerText);
          }
          return "";
        };
        // An untranslated key ("common.enabled") isn't a label.
        const KEY = /^[a-z][\w-]*(\.[\w-]+)+$/;
        const label = (el) =>
          tidy([el.labels?.[0]?.innerText, labelledBy(el), el.getAttribute("aria-label"), el.placeholder, el.title].map((t) => tidy(t)).find((t) => t && !KEY.test(t))) || near(el);
        const valueOf = (el) => String(el.value ?? el.innerText ?? "");
        const chrome = (el) => !!el.closest('header, nav, footer, [role="banner"], [role="navigation"], [role="contentinfo"], [aria-hidden="true"]');
        const TEXT = ["text", "email", "tel", "number", ""];
        const kindOf = (el) => {
          const type = (el.getAttribute("type") || "text").toLowerCase();
          const w = words(el);
          if (type === "password") return "password";
          if (type === "checkbox") return /remember|keep me|stay signed|signed in|trust this|don.t ask again/.test(w + " " + (el.closest("label")?.innerText || "").toLowerCase()) ? "remember" : null;
          if (!TEXT.includes(type)) return null;
          if (/postal|zip|promo|coupon|discount|gift|voucher|referral|donat|amount|area code|country code|flight|booking|tracking/.test(w)) return null;
          if (/\buser ?name\b|\be-?mail\b/.test(w) && !/one.time|otp|verif|passcode|security code/.test(w)) return "username";
          if (/one-time-code|one time|otp|verification|verify|captcha|security code|\bpin\b|passcode|\bcode\b|\btoken\b|\bmfa\b|2fa|authenticat/.test(w)) return "code";
          if (el.getAttribute("autocomplete") === "one-time-code") return "code";
          if (type === "email" || /user|email|e-mail|login|phone|mobile|account|identifier/.test(w)) return "username";
          return null;
        };
        window.__oxbotFields = window.__oxbotFields || 0;
        const mark = (el) => {
          if (!el.dataset.oxbotField) el.dataset.oxbotField = String(++window.__oxbotFields);
          return el.dataset.oxbotField;
        };
        const fields = [];
        const forms = new Set();
        // Boxes by what they are, not only <input>: text areas and the
        // boxes sites build themselves (role="textbox", contenteditable).
        const inputs = deepAll('input, textarea, [role="textbox"], [contenteditable="true"], [contenteditable=""]');
        const typeOf = (el) => (el.tagName === "INPUT" ? el.getAttribute("type") || "text" : "text").toLowerCase();
        const textBox = (el) => TEXT.includes(typeOf(el)) && shown(el) && !el.readOnly && el.getAttribute("aria-readonly") !== "true";
        const SEARCH = /search|find|query|filter|message|chat|comment|feedback|subscribe|newsletter/;
        const notSearch = (el) => typeOf(el) !== "search" && !["searchbox", "combobox"].includes(el.getAttribute("role")) && !SEARCH.test(words(el));
        // The box the person tapped in the picture, if one has focus.
        let focused = document.activeElement;
        while (focused?.shadowRoot?.activeElement) focused = focused.shadowRoot.activeElement;
        // A code split into one box per digit: one field, the first box,
        // its boxes marked in order (fillField types a digit into each).
        const parts = new Set();
        const singles = inputs.filter((el) => textBox(el) && el.maxLength === 1);
        for (const first of singles) {
          if (parts.has(first)) continue;
          const group = singles.filter((el) => el.parentElement?.parentElement === first.parentElement?.parentElement || el.parentElement === first.parentElement);
          if (group.length < 4 || group.length > 8) continue;
          const id = mark(first);
          group.forEach((el, i) => {
            parts.add(el);
            el.dataset.oxbotPart = `${id}-${i}`;
          });
          first.dataset.oxbotSplit = String(group.length);
          fields.push({ el: first, mark: id, kind: "code", label: label(first) || `Code (${group.length} digits)`, filled: false, checked: false, loose: false });
          forms.add(first.form || first.closest("form") || null);
        }
        for (const el of inputs) {
          if (parts.has(el)) continue;
          if (!shown(el) && (el.getAttribute("type") || "").toLowerCase() !== "checkbox") continue;
          const kind = kindOf(el);
          if (!kind) continue;
          const checkLabel = kind === "remember" ? tidy(el.closest("label")?.innerText) : "";
          fields.push({ el, mark: mark(el), kind, label: label(el) || checkLabel, filled: kind === "remember" ? false : valueOf(el).length > 0, checked: kind === "remember" ? el.checked : false, loose: false });
          if (kind !== "remember") forms.add(el.form || el.closest("form") || null);
        }
        // The other boxes of a sign-in form (a client card number, a date
        // of birth, a security answer).
        const signInForm = (el) => forms.has(el.form || el.closest("form") || null);
        if (fields.some((x) => x.kind !== "remember"))
          for (const el of inputs) {
            if (!textBox(el) || chrome(el) || parts.has(el)) continue;
            if (fields.some((x) => x.el === el) || !signInForm(el)) continue;
            fields.push({ el, mark: mark(el), kind: "text", label: label(el), filled: valueOf(el).length > 0, checked: false, loose: false });
          }
        // No box oxbot knows, but the page talks of a code and has one box
        // to type in (a code box named some other way, after "Send code"):
        // that's the code. Never a search box.
        const others = () => inputs.filter((el) => textBox(el) && !parts.has(el) && !fields.some((x) => x.el === el) && notSearch(el) && (!chrome(el) || el === focused));
        if (!fields.some((x) => x.kind !== "remember")) {
          const page = tidy(document.body?.innerText, 3000).toLowerCase();
          const asCode = /\bcode\b|verif|one.?time|passcode|\bpin\b|security number/.test(page);
          const loose = others();
          if (asCode && loose.length === 1 && !/postal|zip|promo|coupon|discount|gift|voucher|referral|donat|amount|search|flight|booking|tracking/.test(words(loose[0]) + " " + label(loose[0]).toLowerCase())) {
            const el = loose[0];
            fields.push({ el, mark: mark(el), kind: "code", label: label(el) || "Code", filled: valueOf(el).length > 0, checked: false, loose: false });
            forms.add(el.form || el.closest("form") || null);
          }
        }
        // Every other box on the page too (never search boxes, headers or
        // footers, unless the person tapped it): the snapshot shows what it
        // is, so nobody is left without a box to type in. These are
        // "loose": they don't keep the card open once oxbot sees the person
        // signed in.
        let n = 0;
        for (const el of others()) {
          if (fields.length >= 8) break;
          n++;
          fields.push({ el, mark: mark(el), kind: "text", label: label(el) || (el === focused ? "The box you tapped" : `Box ${n}`), filled: valueOf(el).length > 0, checked: false, loose: true });
        }
        // Page order, so the device asks in the page's order.
        fields.sort((a, b) => (a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1));
        const boxes = fields.filter((x) => x.kind !== "remember");
        const nameOf = (el) => tidy(el.innerText || el.value || el.getAttribute("aria-label") || el.title, 50);
        const GO = /sign ?in|log ?in|next|continue|submit|verify|confirm|send|done|go\b|proceed/i;
        const SKIP = /forgot|create|register|sign ?up|enrol|help|privacy|terms|cookie|language|français|english|^show|^hide|learn more|contact|feedback|^back$|^cancel$|^close$|^×$/i;
        const BUTTONS = 'button, [role="button"], input[type="submit"], input[type="button"]';
        // Never the main button: asking for the code again is a choice.
        const AGAIN = /resend|send (it |me )?again|new code|another code|didn.t (get|receive)/i;
        // The main button: the sign-in form's own (the one that sends it),
        // else the first "Next"-like button on the page after the boxes.
        let main = null;
        const firstForm = boxes[0] ? boxes[0].el.form || boxes[0].el.closest("form") : null;
        if (firstForm) {
          const own = [...firstForm.querySelectorAll('button[type="submit"], input[type="submit"], button:not([type])')].filter(shown);
          main = own.find((b) => GO.test(nameOf(b)) && !AGAIN.test(nameOf(b))) || own.find((b) => !AGAIN.test(nameOf(b))) || null;
        }
        const radios = [
          ...deepAll('input[type="radio" i]').filter((el) => !chrome(el) && (shown(el) || (el.labels?.[0] && shown(el.labels[0])))),
          ...deepAll('[role="radio"]').filter((el) => shown(el) && !chrome(el)),
        ];
        if (!main && (boxes.length || radios.length)) {
          const after = boxes.at(-1)?.el || radios.at(-1);
          main = deepAll(BUTTONS).find(
            (b) => shown(b) && !chrome(b) && GO.test(nameOf(b)) && !SKIP.test(nameOf(b)) && !AGAIN.test(nameOf(b)) && (!after || after.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING),
          ) || null;
        }
        const choices = [];
        for (const el of radios) {
          const own = el.tagName === "INPUT";
          const text = tidy(el.labels?.[0]?.innerText || el.closest("label")?.innerText || labelledBy(el) || el.getAttribute("aria-label") || (own ? el.value : el.innerText), 80);
          const group = own ? el.name || "" : el.closest('[role="radiogroup"]')?.getAttribute("aria-label") || "radios";
          if (text) choices.push({ mark: mark(el), kind: "radio", label: text, group, checked: own ? el.checked : el.getAttribute("aria-checked") === "true", loose: false });
        }
        // Buttons to choose between ("Text me", "Email me", "I have a
        // code"): with boxes on the page only those of its form, else any
        // in the page's main part, and 2-step links ("Try another way").
        const inForms = (el) => !boxes.length || forms.has(el.form || el.closest("form") || null);
        const TWO_STEP = /text|sms|email|call|phone|voice|code|authenticator|app\b|another way|different|other (way|method|option)/i;
        const candidates = deepAll(BUTTONS + ", a[href]");
        for (const el of candidates) {
          if (el === main || !shown(el) || chrome(el)) continue;
          const text = nameOf(el);
          if (!text || text.length > 50 || SKIP.test(text)) continue;
          if (el.tagName === "A" && el.getAttribute("role") !== "button" && !TWO_STEP.test(text)) continue;
          if (!inForms(el)) continue;
          if (choices.some((c) => c.label === text)) continue;
          // A 2-step choice, or a button of a sign-in form: it keeps the
          // card open. Any other button is loose.
          const strong = TWO_STEP.test(text) || (boxes.some((x) => !x.loose) && forms.has(el.form || el.closest("form") || null));
          choices.push({ mark: mark(el), kind: "button", label: text, group: "", checked: false, loose: !strong });
          if (choices.length >= 8) break;
        }
        // The page's heading: the last one before the form, else the first.
        const heads = [...document.querySelectorAll('h1, h2, h3, legend, [role="heading"]')].filter((h) => shown(h) && !chrome(h) && tidy(h.innerText));
        const anchor = boxes[0]?.el || radios[0] || choices[0] && document.querySelector(`[data-oxbot-field="${choices[0].mark}"]`);
        const before = anchor ? heads.filter((h) => h.compareDocumentPosition(anchor) & Node.DOCUMENT_POSITION_FOLLOWING) : [];
        const heading = tidy((before.at(-1) || heads[0])?.innerText, 140);
        // Everything on screen a person could fill in or press, for the
        // AI to pick what signing in needs (never what's typed in them).
        const onScreen = [];
        for (const el of deepAll('input, textarea, select, button, a[href], [role="button"], [role="link"], [role="radio"], [role="checkbox"], [role="textbox"], [contenteditable="true"]')) {
          if (onScreen.length >= 45 || !shown(el)) continue;
          const tag = el.tagName.toLowerCase();
          const type = (el.getAttribute("type") || "").toLowerCase();
          if (["hidden", "image", "reset", "file"].includes(type)) continue;
          const role = el.getAttribute("role");
          const kind =
            type === "password" ? "password box" :
            type === "checkbox" || role === "checkbox" ? "checkbox" :
            type === "radio" || role === "radio" ? "radio" :
            tag === "select" ? "dropdown" :
            ["submit", "button"].includes(type) || tag === "button" || role === "button" ? "button" :
            tag === "a" || role === "link" ? "link" : "text box";
          const name = kind.endsWith("box") || kind === "dropdown" ? label(el) || tidy(split(el.name || el.id)) : tidy(nameOf(el) || label(el), 70);
          if (!name && kind !== "text box" && kind !== "password box") continue;
          const group = kind === "radio" ? tidy(el.closest("fieldset")?.querySelector("legend")?.innerText || el.closest('[role="radiogroup"]')?.getAttribute("aria-label")) : "";
          onScreen.push({ mark: mark(el), kind, label: name, group, edge: chrome(el), checked: kind === "radio" || kind === "checkbox" ? !!el.checked || el.getAttribute("aria-checked") === "true" : undefined, type, autocomplete: el.getAttribute("autocomplete") || "" });
        }
        const SIGNED_OUT = /^(sign|log)[\s-]?(out|off)$/i;
        const signOut = [...document.querySelectorAll('a, button, [role="button"], [role="menuitem"]')].some((el) => SIGNED_OUT.test(tidy(el.innerText || el.getAttribute("aria-label"))));
        return {
          fields: fields.map(({ el, ...x }) => x),
          choices,
          button: main ? { mark: mark(main), label: nameOf(main), loose: !boxes.some((x) => !x.loose) && !radios.length } : null,
          heading,
          candidates: onScreen,
          text: tidy(document.body?.innerText, 900),
          signOut,
        };
      })
      .catch(() => null);
    if (!found) continue;
    // A frame's loose boxes (a chat widget's) only with a sign-in in it.
    if (f > 0 && !found.fields.some((x) => !x.loose && x.kind !== "remember")) found.fields = found.fields.filter((x) => !x.loose);
    for (const x of found.fields) fields.push({ id: `${f}:${x.mark}`, kind: x.kind, label: x.label, filled: x.filled, checked: x.checked, loose: x.loose });
    for (const x of found.choices) choices.push({ id: `${f}:${x.mark}`, kind: x.kind, label: x.label, group: x.group, checked: x.checked, loose: x.loose });
    if (!button && found.button) button = { id: `${f}:${found.button.mark}`, label: found.button.label, loose: found.button.loose };
    for (const x of found.candidates ?? []) if (candidates.length < 60) candidates.push({ id: `${f}:${x.mark}`, ...x, mark: undefined });
    if (f === 0) pageText = found.text ?? "";
    signOut ||= !!found.signOut;
    // The frame with the form names it; else the page's own.
    if (found.heading && (!heading || (f > 0 && found.fields.length))) heading = found.heading;
  }
  // Not a sign-in page yet (a site's home page): none of its boxes or
  // buttons are asked for ("Choose a product" isn't signing in). Only its
  // way to the sign-in form, its own Sign in link, is offered.
  // Only what signing in needs. A box is asked for only if it's a sign-in
  // box (never a loose one), and a sign-up or newsletter form isn't a
  // sign-in. A choice is a way to sign in or to get a code, never the
  // page's others (a province, "Get the app", "Book a call").
  const SIGNUP = /\b(sign[\s-]?up|register|create (an |your )?account|get started|subscribe|newsletter|join (now|free|us)|start (your )?free)\b/i;
  const SIGNIN = /\b(sign[\s-]?(in|on)|log[\s-]?(in|on)|login)\b/i;
  const SENDS = /\b(text|sms|e-?mail|call|phone)\s+(me|my|it)\b|\b(send|get|resend|email|text|receive)\b[^.]{0,24}\b(code|passcode)\b|\bverif(y|ication)\b|one[- ]time|passcode|authenticat|\bvia (text|sms|e-?mail|phone|call)\b|another way|different (way|method)|\b(have|enter|use|got) (a |the |my )?(code|passcode)\b/i;
  const DELIVERY = /\b(text|sms|e-?mail|call|phone|voice|authenticator|app)\b/i;
  const WAY = /sign|log|pass(key|code|word)|code|\btext\b|sms|e-?mail|call|phone|google|apple|facebook|microsoft|continue|next|send|verif|authent|another|different|remember/i;
  let asked = fields.filter((x) => !x.loose);
  const password = asked.some((x) => x.kind === "password");
  if (!password && button && SIGNUP.test(button.label) && !SIGNIN.test(button.label)) {
    asked = asked.filter((x) => x.kind === "code");
    button = null;
  }
  // A box with no button to send it and no password or code (a promo's
  // email box) isn't a sign-in form.
  if (!password && !button && !asked.some((x) => x.kind === "code")) asked = [];
  const boxes = asked.some((x) => x.kind !== "remember");
  const seen = new Set();
  const kept = choices.filter((x) => {
    if (x.loose || JUNK.test(x.label) || seen.has(x.label) || (SIGNUP.test(x.label) && !SIGNIN.test(x.label))) return false;
    seen.add(x.label);
    if (x.kind === "radio") return boxes || DELIVERY.test(x.label) || DELIVERY.test(x.group);
    return boxes ? WAY.test(x.label) && !/^(info|visibility|show|hide|help|get the app)$/i.test(x.label) : SENDS.test(x.label);
  });
  if (!boxes && !kept.length) {
    const way = await signInWay(page);
    if (way?.many) return { fields: [], choices: way.many, button: null, heading, candidates, text: pageText, signOut };
    return { fields: [], choices: way ? [way] : [], button: null, heading, notYet: true, candidates, text: pageText, signOut };
  }
  // Choices with no box yet (which kind of account): the page's way in, if
  // it shows one ("Log in" under the chosen kind), goes with them.
  if (!boxes) {
    const way = await signInWay(page);
    for (const w of way?.many ?? (way ? [way] : [])) if (!kept.some((x) => x.label === w.label)) kept.push(w);
  }
  return { fields: asked.slice(0, 8), choices: kept.slice(0, 8), button, heading, candidates, text: pageText, signOut };
}

// The page's own way to its sign-in form: the visible link or button that
// best reads as signing in ("Sign In", "Sign on to Online Banking", "Log In /
// Account", "Login My TELUS"), never signing up or out, as a choice.
async function signInWay(page) {
  const found = await page
    .evaluate((junk) => {
      const JUNK_RE = new RegExp(junk, "i");
      const SIGN = /\b(sign[\s-]?(in|on)|log[\s-]?(in|on)|login|logon)\b/i;
      const NOT = /\b(sign[\s-]?out|log[\s-]?out|forgot|trouble|reset|with (google|apple|facebook|microsoft)|signed)\b/i;
      const HREF = /sign-?in|log-?in|signon|logon|\/auth|my-?account|youraccount|\/account\b/i;
      const shown = (el) => {
        const r = el.getBoundingClientRect();
        const st = getComputedStyle(el);
        return r.width > 4 && r.height > 4 && st.visibility !== "hidden" && st.display !== "none";
      };
      const tidy = (t) => (t || "").replace(/\s+/g, " ").trim();
      let best = null;
      const all = [];
      // Inside web components too (a header built as one).
      const SEL = 'a, button, [role="button"], [role="link"], input[type="button"], input[type="submit"]';
      const deep = (root, out = []) => {
        out.push(...root.querySelectorAll(SEL));
        for (const el of root.querySelectorAll("*")) if (el.shadowRoot) deep(el.shadowRoot, out);
        return out;
      };
      for (const el of deep(document)) {
        if (!shown(el)) continue;
        const text = tidy(el.innerText || el.value);
        const names = [text, tidy(el.getAttribute("aria-label")), tidy(el.getAttribute("title"))].filter(Boolean);
        if (!names.length || names.some((n) => NOT.test(n) || JUNK_RE.test(n))) continue;
        const href = el.getAttribute("href") || "";
        let score = 0;
        if (names.some((n) => SIGN.test(n))) score = 10;
        else if (HREF.test(href) && names.some((n) => /\bmy\b|account/i.test(n))) score = 4;
        else continue;
        if (names.some((n) => /^(sign[\s-]?in|log[\s-]?in|login|sign on)$/i.test(n))) score += 5;
        if (text && text.length <= 30) score += 2;
        if (HREF.test(href)) score += 1;
        if (el.getBoundingClientRect().top < 220) score += 2;
        if (names.some((n) => /^(register|sign[\s-]?up)/i.test(n))) score -= 6;
        const label = (text && text.length <= 40 ? text : names.find((n) => n.length <= 60) || text.slice(0, 40)).replace(/^(Go )+(?=Go )/, "");
        const exactName = names.some((n) => /^(sign[\s-]?in|log[\s-]?in|login|sign on)$/i.test(n));
        all.push({ el, score, label, exact: exactName });
        if (!best || score > best.score) best = all.at(-1);
      }
      if (!best) return null;
      // Several sign-ins and none plainly "Sign in" (GCKey, a bank, a
      // province): the person picks, up to four. Else the best one.
      const top = all.filter((x) => x.score >= 10).sort((a, b) => b.score - a.score);
      const exact = top.some((x) => x.exact);
      const labels = new Set();
      const to = (x) => x.el.getAttribute("href") || x.label;
      let picks = (exact ? [best] : top).filter((x) => !labels.has(to(x)) && labels.add(to(x))).slice(0, 4);
      // All just "sign in" in other words (Sign In / Register, Hej! Log in
      // or join): one way in, the best.
      const plain = (l) => !l.replace(/\b(sign[\s-]?(in|on)|log[\s-]?(in|on)|login|register|join|now|or|and|for|details|to|your|my|account|hej)\b|[!/&,.|-]/gi, "").trim();
      if (picks.every((x) => plain(x.label))) picks = [best];
      return picks.map((x, i) => {
        x.el.dataset.oxbotField = String(9001 + i);
        return x.label;
      });
    }, JUNK.source)
    .catch(() => null);
  if (!found?.length) return null;
  const ways = found.map((label, i) => ({ id: `0:${9001 + i}`, kind: "button", label, group: "", checked: false, loose: false }));
  // One way in: pressed for the person. Several: theirs to pick.
  return ways.length === 1 ? ways[0] : { many: ways };
}

// A page that isn't the sign-in form yet: its Sign in link pressed once (a
// page is tried once, so a menu it opens stays for the person), and what
// it then shows.
async function toSignInForm(adapter, page, step) {
  const way = step.notYet && step.choices[0];
  adapter.signInWaysTried ??= new Set();
  if (!way) return step;
  if (adapter.signInWaysTried.has(page.url())) {
    // The menu its Sign in opened, while it's still open.
    const menu = adapter.signInMenu;
    if (menu?.url !== page.url()) return step;
    const open = await page
      .evaluate((ids) => ids.some((id) => {
        const el = document.querySelector(`[data-oxbot-field="${id.split(":")[1]}"]`);
        return el && el.getBoundingClientRect().height > 4;
      }), menu.choices.map((c) => c.id))
      .catch(() => false);
    return open ? { ...step, choices: menu.choices } : step;
  }
  adapter.signInWaysTried.add(page.url());
  const pages = page.context().pages().length;
  const before = await shownLinks(page);
  const wasUrl = page.url();
  await pressField(page, way.id).catch(() => {});
  await page.waitForLoadState("domcontentloaded", { timeout: 8000 }).catch(() => {});
  await page.waitForTimeout(1200);
  // A sign-in that opened in a new tab: that one is the sign-in page now.
  const now = page.context().pages();
  const next = now.length > pages ? now.at(-1) : page;
  if (next !== page) {
    await next.waitForLoadState("domcontentloaded", { timeout: 8000 }).catch(() => {});
    if (!adapter.signInPages.includes(next)) adapter.signInPages.push(next);
  }
  // A sign-in page drawn by script after it loads: wait for its form.
  let after = await signInStep(next);
  for (let i = 0; i < 8 && !after.fields.length && !after.choices.length; i++) {
    await next.waitForTimeout(1000);
    after = await signInStep(next);
  }
  // Its Sign in opened a menu (which account: "Online services", "Group
  // benefits"), not a page: what appeared are the choices.
  if (next === page && after.notYet && next.url() === wasUrl) {
    const seen = new Set();
    const appeared = (await shownLinks(page, before)).filter((x) => {
      const keep = !JUNK.test(x.label) && !seen.has(x.label) && (!SIGNUP_WORDS.test(x.label) || SIGNIN_WORDS.test(x.label));
      seen.add(x.label);
      return keep;
    });
    if (appeared.length) {
      adapter.signInMenu = { url: page.url(), choices: appeared };
      return { ...after, choices: appeared };
    }
  }
  return after;
}

// The page's visible links and buttons, by name; with `before`, only those
// that weren't showing then (a menu just opened), as choices.
async function shownLinks(page, before) {
  return page
    .evaluate((before) => {
      const shown = (el) => {
        const r = el.getBoundingClientRect();
        const st = getComputedStyle(el);
        return r.width > 4 && r.height > 4 && st.visibility !== "hidden" && st.display !== "none";
      };
      const name = (el) => (el.getAttribute("aria-label") || el.innerText || "").replace(/\s+/g, " ").trim();
      const els = [...document.querySelectorAll('a, button, [role="button"], [role="link"], [role="menuitem"]')].filter((el) => shown(el) && name(el));
      if (!before) return els.map(name);
      const had = new Set(before);
      const fresh = els
        .filter((el) => !had.has(name(el)) && name(el).length <= 60)
        .slice(0, 6);
      // Entries named alike ("Log in" under each kind of account) say
      // which: the nearest text around them that isn't their own name.
      const count = {};
      for (const el of fresh) count[name(el)] = (count[name(el)] || 0) + 1;
      const which = (el) => {
        let up = el.parentElement;
        for (let i = 0; i < 4 && up; i++, up = up.parentElement) {
          const line = (up.innerText || "").split("\n").map((l) => l.trim()).find((l) => l && l !== name(el));
          if (line) return `${line.slice(0, 40)}: ${name(el)}`;
        }
        return name(el);
      };
      return fresh.map((el, i) => {
        el.dataset.oxbotField = String(9100 + i);
        return { id: `0:${9100 + i}`, kind: "button", label: count[name(el)] > 1 ? which(el) : name(el), group: "", checked: false, loose: false };
      });
    }, before ?? null)
    .catch(() => []);
}

// The sign-in boxes alone (see signInStep).
export async function signInFields(page) {
  return (await signInStep(page)).fields;
}

// What signin_frame and signin_state say of a step.
function stepOut(step) {
  return { fields: step.fields, choices: step.choices, button: step.button, heading: step.heading, candidates: step.candidates ?? [], text: step.text ?? "", sign_out: !!step.signOut };
}

// The whole page as a JPEG (to about 4000 CSS pixels down), its main button
// scrolled into view first: a page that scrolls inside a panel shows it.
async function fullShot(page, buttonId) {
  if (buttonId) await fieldLocator(page, buttonId).scrollIntoViewIfNeeded({ timeout: 2000 }).catch(() => {});
  const [width, tall] = await page.evaluate(() => [
    innerWidth,
    Math.max(innerHeight, document.documentElement.scrollHeight, document.body?.scrollHeight ?? 0),
  ]);
  const height = Math.min(tall, 4000);
  const image = await page.screenshot({
    type: "jpeg",
    quality: 55,
    scale: "css",
    fullPage: true,
    clip: { x: 0, y: 0, width, height },
  });
  return { image: image.toString("base64"), width, height };
}

// One of the page's choices: a radio is chosen; a button or link pressed.
async function pressField(page, field) {
  const el = fieldLocator(page, field);
  const radio = (await el.getAttribute("type", { timeout: 3000 }).catch(() => ""))?.toLowerCase() === "radio";
  if (radio) {
    try {
      await el.check({ timeout: 3000 });
    } catch {
      await el.evaluate((x) => (x.labels?.[0] || x.closest("label") || x).click());
    }
    return;
  }
  await clickThrough(el);
}

// Clicks as a person would; when something covers it (a cookie pop-up, a
// sticky bar), the element's own click, which nothing covers.
async function clickThrough(el) {
  try {
    await el.click({ timeout: 4000 });
  } catch {
    await el.scrollIntoViewIfNeeded({ timeout: 2000 }).catch(() => {});
    await el.evaluate((x) => x.click(), undefined, { timeout: 3000 });
  }
}

function fieldLocator(page, field) {
  const [f, mark] = String(field ?? "").split(":");
  const frame = page.frames()[Number(f)];
  if (!frame || !/^\d+$/.test(mark ?? "")) throw new Error("That field isn't on the page any more");
  return frame.locator(`[data-oxbot-field="${mark}"]`).first();
}

// Fills a box as typing would (sites that watch keys see them), else sets it.
async function fillField(page, field, text) {
  const box = fieldLocator(page, field);
  // What the person typed is theirs: the bot's page reads show it hidden.
  await box.evaluate((el) => (el.dataset.oxbotSecret = "1")).catch(() => {});
  // A code in one box per digit: a digit into each.
  const split = Number(await box.getAttribute("data-oxbot-split", { timeout: 2000 }).catch(() => null)) || 0;
  if (split > 1) {
    const [f, mark] = String(field).split(":");
    const frame = page.frames()[Number(f)];
    const digits = [...String(text).replace(/\s+/g, "")].slice(0, split);
    for (let i = 0; i < digits.length; i++) {
      const part = frame.locator(`[data-oxbot-part="${mark}-${i}"]`).first();
      await part.evaluate((el) => (el.dataset.oxbotSecret = "1")).catch(() => {});
      await part.click({ timeout: 3000 }).catch(() => {});
      await part.fill("", { timeout: 3000 }).catch(() => {});
      await part.pressSequentially(digits[i], { delay: 15, timeout: 3000 }).catch(() => part.fill(digits[i], { timeout: 3000 }));
    }
    return;
  }
  await box.click({ timeout: 5000 }).catch(() => {});
  try {
    await box.fill("", { timeout: 5000 });
    await box.pressSequentially(text, { delay: 15, timeout: 15000 });
  } catch {
    await box.fill(text, { timeout: 5000 });
  }
}

// Sends the box's form: its own submit button, else Enter in the box.
async function submitField(page, field) {
  const box = fieldLocator(page, field);
  const sent = await box
    .evaluate((el) => {
      const form = el.form || el.closest("form");
      const button = form?.querySelector('button[type="submit"], input[type="submit"], button:not([type])');
      if (button && !button.disabled) {
        button.click();
        return true;
      }
      return false;
    })
    .catch(() => false);
  if (!sent) await box.press("Enter", { timeout: 5000 });
}

// Ticks (or clears) the site's own checkbox; one hidden behind a styled
// box is clicked through its label.
async function checkField(page, field, on) {
  const box = fieldLocator(page, field);
  try {
    await box.setChecked(on, { timeout: 3000 });
  } catch {
    await box.evaluate((el, want) => {
      if (el.checked === want) return;
      const label = el.closest("label") || (el.id && document.querySelector(`label[for="${CSS.escape(el.id)}"]`));
      (label || el).click();
    }, on);
  }
}
