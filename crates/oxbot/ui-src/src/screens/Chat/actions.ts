// What the chat does with the server: following a bot, paging back,
// opening a report, uploading files. Browser-side (it uploads with XHR).
import { makeThumb } from "./thumb";
import type { App } from "../../app/context";
import type { BotInfo } from "../../net/protocol";
import { type BotChat, type ChatState, PAGE, reportKey, uploading } from "../../state/chat";
import type { ConnectionState } from "../../state/connection";
import { HOME_LEADS } from "../../state/sidebar";
import { local } from "../../state/store";
import { deviceBridge } from "../../web/address";

/** Whether it's someone else's private bot (listed, but it won't open). */

export const isLocked = (info: BotInfo | undefined) => !!info?.locked;

/** Starts following a bot: its latest page if we have nothing yet, else
 *  everything after what we have (a reconnect catches up this way). */
export function follow(app: App, id: string, b: BotChat | undefined) {
  if (b && b.lastSeq > 0) app.send({ type: "subscribe", bot: id, since: b.lastSeq });
  else app.send({ type: "open_bot", bot: id, limit: PAGE });
}

/** Asks for the page before the oldest one shown, once the chat is
 *  scrolled near its top (or too short to scroll). */
export function maybeLoadOlder(app: App, log: HTMLElement | null) {
  const s = app.store.getState();
  const id = s.ui.current;
  const b = id ? s.chat.bots[id] : undefined;
  if (!id || !b || !b.hasOlder || b.loadingOlder || !b.firstSeq || isLocked(s.bots.byId[id])) return;
  if (log && log.scrollTop > 300) return;
  if (app.send({ type: "older", bot: id, before: b.firstSeq, limit: PAGE })) app.dispatch(local("chat/olderAsked", { bot: id }));
}

/** Asks the home computer for a report; away from it, shows the copy kept here. */
export function openReport(app: App, bot: string, id: string) {
  const key = reportKey(bot, id);
  app.dispatch(local("chat/wantReport", { key }));
  const s = app.store.getState();
  if (s.connection.status === "open" && app.send({ type: "open_report", bot, id, utc_offset_min: -new Date().getTimezoneOffset() })) return;
  if (s.chat.reports[key]) {
    app.dispatch(local("chat/wantReport", { key: null }));
    app.dispatch(local("ui/open", { dialog: "report", arg: key }));
    return;
  }
  app.toast(app.phone ? "Opens when you're back on the home Wi-Fi." : "Not connected. The report opens once oxbot is back.", true);
}

// ---------- files
export const MB = 1024 * 1024;
const MAX_FILES = 10;
const MAX_FILE = 25 * MB;
const MAX_VIDEO = 200 * MB;
export const MAX_TEXT = 1000000;
const VIDEO = /\.(mov|mp4|m4v)$/i;
/** The Records bot: files sent to it are kept in Records. */
export const NOTES_BOT = "home-notes";

export const PHONE_FILES = "Update the Oxbot app on this phone to send files from it.";

export function sizeText(n: number): string {
  return n >= MB ? `${(n / MB).toFixed(n >= 10 * MB ? 0 : 1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`;
}

/** Uploads in flight, by chip key, so a removed chip stops its upload. */
const xhrs = new Map<number, XMLHttpRequest>();

export function addFiles(app: App, list: FileList | File[] | null) {
  const files = [...(list ?? [])];
  const s = app.store.getState();
  const bot = s.ui.current;
  if (!bot || !files.length) return;
  // A phone reaches the home computer only through its app, which sends
  // files too (an older app can't).
  if (!canAttach(app)) { app.toast(PHONE_FILES, true); return; }
  if (!s.bots.byId[bot] || isLocked(s.bots.byId[bot])) return;
  // A sleeping home wakes now, while the file is described: it takes it.
  app.wake();
  for (const file of files) {
    const chips = app.store.getState().chat.drafts[bot] ?? [];
    if (chips.filter((c) => c.state !== "error").length >= MAX_FILES) { app.toast(`oxbot takes up to ${MAX_FILES} files per message.`, true); break; }
    const name = file.name || "pasted file";
    const video = VIDEO.test(name);
    const cap = video ? MAX_VIDEO : MAX_FILE;
    const big = file.size > cap;
    app.dispatch(local("chat/addChip", {
      chip: {
        bot, name, size: file.size, progress: 0, att: null,
        state: big ? "error" : "uploading",
        error: big ? `${name} is ${sizeText(file.size)}; oxbot takes ${video ? "videos" : "files"} up to ${cap / MB} MB.` : "",
      },
    }));
    if (big) continue;
    const key = app.store.getState().chat.chipSeq;
    // A photo shows as a small picture on its chip, and in the chat once sent.
    if (bot !== NOTES_BOT) void makeThumb(file).then((thumb) => thumb && app.dispatch(local("chat/chip", { bot, key, patch: { thumb } })));
    // A phone's upload goes straight to the home: it waits until the home
    // is awake (woken above), as a message does.
    void whenOpen(app).then((ok) => {
      if (ok) upload(app, bot, key, name, file);
      else app.dispatch(local("chat/chip", { bot, key, patch: { state: "error", error: `Couldn't reach ${app.phone?.homeComputer || "the home computer"} to send ${name}. Try again in a minute.` } }));
    });
  }
  // It waits on the box for a caption: Send sends it (held until it's up).
}

/** Resolves once the home is connected (true), or once waking it failed or
 *  two minutes passed (false). */
export function whenOpen(app: App, limitMs = 120_000): Promise<boolean> {
  return new Promise((done) => {
    let woke = false;
    let off = () => {};
    const timer = setTimeout(() => {
      off();
      done(false);
    }, limitMs);
    const check = () => {
      const status = app.store.getState().connection.status;
      if (status === "waking" || status === "connecting") woke = true;
      const fin = status === "open" ? true : woke && (status === "closed" || status === "asleep") ? false : null;
      if (fin === null) return false;
      clearTimeout(timer);
      off();
      done(fin);
      return true;
    };
    if (check()) return;
    off = app.store.subscribe(() => {
      check();
    });
  });
}

/** Whether files can be attached here: always on the home computer or a
 *  browser, on a phone only through an app that sends them. */
export function canAttach(app: App): boolean {
  return !app.phone || !!deviceBridge(window)?.upload;
}

/** Chips removed while their file was still going over a phone's link. */
const dropped = new Set<number>();

/** A message sent while the home computer slept: it goes once connected
 *  (and its files are up). If waking fails it stays in the box. Called on
 *  every change of the store. */
export function sendWhenAwake(app: App, was: ConnectionState["status"]) {
  const s = app.store.getState();
  if (!s.connection.sendWhenOpen) return;
  const status = s.connection.status;
  if (status === "open") {
    if (uploading(s.chat, s.ui.current)) return;
    app.dispatch(local("connection/sendWhenOpen", { on: false }));
    // A file that didn't go up: not sent without it (the bot would get the
    // words and no picture). The chip says why; the message stays.
    const bot = s.ui.current;
    if (bot && (s.chat.drafts[bot] ?? []).some((c) => c.state === "error")) {
      app.toast("A file didn't upload, so nothing was sent. Remove it or try again; your message is still here.", true);
      return;
    }
    sendMessage(app);
  } else if ((status === "closed" || status === "asleep") && (was === "waking" || was === "connecting")) {
    app.dispatch(local("connection/sendWhenOpen", { on: false }));
    app.toast(`Couldn't reach ${app.phone?.homeComputer || "the home computer"}. Your message is still here: try again in a minute.`, true);
  }
}

/** Sends a file over the phone's link (no progress to show: it's one go). */
function uploadFromPhone(app: App, bot: string, key: number, name: string, file: File) {
  const device = deviceBridge(window);
  // The upload wakes a sleeping home computer; the link comes up with it.
  app.wake();
  const patch = (p: Record<string, unknown>) => app.dispatch(local("chat/chip", { bot, key, patch: p }));
  if (!device?.upload) { patch({ state: "error", error: PHONE_FILES }); return; }
  patch({ progress: 0.5 });
  device.upload(bot, name, file).then(
    (text) => {
      let body: { id?: string; error?: string } | null = null;
      try { body = JSON.parse(text); } catch { body = null; }
      if (dropped.delete(key)) {
        // Removed while it went: the home computer deletes it.
        if (body?.id) app.send({ type: "drop_upload", bot, id: body.id });
        return;
      }
      if (body?.id) patch({ state: "ready", att: body });
      else patch({ state: "error", error: body?.error || "The file didn't upload." });
    },
    (why) => { if (!dropped.delete(key)) patch({ state: "error", error: String(why) || "The file didn't upload." }); },
  );
}

function upload(app: App, bot: string, key: number, name: string, file: File) {
  if (app.phone) { uploadFromPhone(app, bot, key, name, file); return; }
  const as = new URLSearchParams(location.search).get("as");
  const q = new URLSearchParams({ bot, name });
  if (as) q.set("as", as);
  const xhr = new XMLHttpRequest();
  xhrs.set(key, xhr);
  xhr.open("POST", `/upload?${q}`);
  // The home computer's key goes in a header, not the address.
  if (app.key && !as) xhr.setRequestHeader("X-Oxbot-Key", app.key);
  const patch = (p: Record<string, unknown>) => app.dispatch(local("chat/chip", { bot, key, patch: p }));
  xhr.upload.onprogress = (e) => { if (e.lengthComputable) patch({ progress: e.loaded / e.total }); };
  const failed = (why: string) => { xhrs.delete(key); patch({ state: "error", error: why }); };
  xhr.onload = () => {
    let body: { id?: string; error?: string } | null = null;
    try { body = JSON.parse(xhr.responseText); } catch { body = null; }
    if (xhr.status === 200 && body?.id) { xhrs.delete(key); patch({ state: "ready", att: body }); return; }
    failed(body?.error || xhr.responseText || "The file didn't upload.");
  };
  xhr.onerror = () => failed("The file didn't upload: oxbot isn't reachable.");
  xhr.send(file);
}

export function removeChip(app: App, bot: string, key: number) {
  const chip = (app.store.getState().chat.drafts[bot] ?? []).find((c) => c.key === key);
  if (!chip) return;
  xhrs.get(key)?.abort();
  xhrs.delete(key);
  if (chip.state === "uploading") dropped.add(key);
  // Uploaded but not sent: the home computer deletes it.
  if (chip.state === "ready" && chip.att) app.send({ type: "drop_upload", bot, id: chip.att.id });
  app.dispatch(local("chat/removeChip", { bot, key }));
}

/** Sends the message box with its files. */
export function sendMessage(app: App, opts: { quiet?: boolean } = {}) {
  const s = app.store.getState();
  const bot = s.ui.current;
  if (!bot) return;
  const text = s.chat.input.trim();
  const chips = s.chat.drafts[bot] ?? [];
  // Files still on their way (a phone's go once the home is awake): the
  // message goes as soon as they're up (sendWhenAwake), without pressing
  // Send again.
  if (uploading(s.chat, bot)) {
    app.dispatch(local("connection/sendWhenOpen", { on: true }));
    if (app.phone && s.connection.status !== "open") app.wake();
    if (!opts.quiet) app.toast("It sends as soon as the files are up.");
    return;
  }
  const ready = chips.filter((c) => c.state === "ready" && c.att);
  const files = ready.map((c) => (c.att as { id: string }).id);
  // The plan decides who reads files: on Pro the bot reads them all;
  // the Family Planner has no AI, so they stay on the home computer.
  const ai_files = s.home.profile?.ai_off ? [] : files;
  // Records: what the person said about each file, to file it by.
  const notes =
    bot === NOTES_BOT
      ? ready.map((c) => ({ id: (c.att as { id: string }).id, note: c.note ?? { title: "", day: "", topic: "", tags: [], people: [] } }))
      : [];
  if (!text && !files.length) return;
  // The pictures of the photos the AI may read go with them, for the chat.
  const thumbs = ready.filter((c) => c.thumb && ai_files.includes((c.att as { id: string }).id)).map((c) => ({ id: (c.att as { id: string }).id, data: c.thumb as string }));
  if (text.length > MAX_TEXT) { app.toast("That message is too long to send (over 1 MB). Attach it as a file instead.", true); return; }
  stopDictation(app);
  // A phone whose home computer sleeps (or is away): sending wakes it, and
  // the message stays in the box until it's connected (sendWhenAwake).
  if (app.phone && s.connection.status !== "open") {
    app.dispatch(local("connection/sendWhenOpen", { on: true }));
    app.wake();
    return;
  }
  // Offline: the message stays in the box, to send once oxbot is back.
  if (s.connection.status !== "open" || !app.send({ type: "send", bot, text, files, ai_files, notes, thumbs })) {
    app.toast("Not connected yet. Your message is still here: send it once you're back on.", true);
    return;
  }
  app.dispatch(local("chat/sent", { bot, text }));
}

// ---------- dictation: the home computer's microphone, through the server
export function startDictation(app: App, box: HTMLTextAreaElement | null) {
  const s = app.store.getState();
  if (!s.connection.settings?.dictation || s.chat.dictating) return;
  const value = s.chat.input;
  let before = box ? value.slice(0, box.selectionStart) : value;
  const after = box ? value.slice(box.selectionEnd) : "";
  if (before && !/\s$/.test(before)) before += " ";
  if (!app.send({ type: "dictate", on: true })) { app.toast("Not connected to oxbot.", true); return; }
  app.dispatch(local("chat/dictating", { at: { before, after } }));
}

export function stopDictation(app: App) {
  if (!app.store.getState().chat.dictating) return;
  app.send({ type: "dictate", on: false });
  app.dispatch(local("chat/dictating", { at: null }));
}

/** Settings → General, where the AI account is (the banner's and the note's buttons). */
export function openEngines(app: App) {
  app.dispatch(local("ui/side", { open: false }));
  app.dispatch(local("ui/open", { dialog: "settings", arg: "setGeneral" }));
}

export type { ChatState };

/** What tapping a chat says on the Family Planner (no AI): chats are shown
 *  but can't be used. */
export const PREMIUM_CHAT = "Chats need Pro, which adds AI for the whole family.";

/** What New bot says on the Family Planner. */
export const PREMIUM_BOTS = "Making your own bots needs Pro, which adds AI for the whole family.";
/** The Bots tab on the Family Planner: greyed, and this when tapped. */
export const PREMIUM_BOTS_TAB = "Bots come with Pro, which adds AI for the whole family. Upgrading from the app is coming soon.";

/** Shows what needs Pro: a note across the bottom that stays a while. */
export function premiumNote(app: App, text: string): void {
  app.dispatch(local("ui/toast", { text, wide: true }));
}

/** Opens `bot`'s chat at message `seq` (a Meal Plan recipe from the chat):
 *  a Home bot's view switches to show its chat (beside the view on a wide
 *  screen, alone on a phone); the chat scrolls there and marks it. */
export function openChatAt(app: Pick<App, "store" | "dispatch">, bot: string, seq: number, phone: boolean) {
  const s = app.store.getState();
  const lead = HOME_LEADS.find((h) => h.id === bot);
  if (s.ui.current !== bot) app.dispatch(local("ui/select", { bot }));
  if (lead) {
    const mode = s.ui.homeMode[lead.page] ?? "split";
    if (phone || mode === "full") app.dispatch(local("ui/homeMode", { page: lead.page, mode: phone ? "chat" : "split" }));
  } else if (s.bots.byId[bot]?.view) {
    // A bot with its own page: its chat, where the reply is.
    const mode = s.ui.homeMode.view ?? "split";
    if (phone || mode === "full") app.dispatch(local("ui/homeMode", { page: "view", mode: phone ? "chat" : "split" }));
  }
  app.dispatch(local("ui/jump", { bot, seq }));
}
