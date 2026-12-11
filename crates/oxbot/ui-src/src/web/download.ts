// Downloading a file the app shows (a chat file, a bot's file, a record),
// beside opening it: a phone app saves it itself (Android's Downloads
// folder, an iPhone's Save to Files); a page on the home computer fetches
// the bytes from it and saves them as any web download.
import type { DeviceBridge } from "./address";

/** Downloads one file; resolves to what to tell the person ("Saved to
 *  Downloads"), or null when the phone showed its own screen for it. */
export type Download = () => Promise<string | null>;

export interface Downloads {
  /** A file sent in bot `bot`'s chat (message `seq`, file `id`), or handed
   *  over under a reply; null when this app can't (an old phone app). */
  chatFile: ((bot: string, seq: number, id: string, name: string) => Download) | null;
  /** Record `id` (named `name`); null when this app can't. */
  record: ((id: number, name: string) => Download) | null;
}

/** What a phone's download said, for the person. */
export function savedText(where: string | null | undefined): string | null {
  return where === "downloads" ? "Saved to Downloads" : null;
}

/** How a page on the home computer reaches it: its key (none for a test
 *  page named with `as`), and how it fetches and saves. */
export interface HomePage {
  key: string;
  as: string | null;
  fetch: (url: string, init: RequestInit) => Promise<Response>;
  save: (blob: Blob, name: string) => void;
}

/** The downloads this app can do. A phone app downloads through its
 *  bridge, and only one made with Download (else none: the button hides);
 *  a page without a bridge fetches from the home computer. */
export function downloads(device: DeviceBridge | undefined, home: HomePage): Downloads {
  if (device) {
    const chat = device.downloadChatFile?.bind(device);
    const rec = device.downloadRecord?.bind(device);
    return {
      chatFile: chat ? (bot, seq, id, name) => () => chat(bot, seq, id, name).then(savedText) : null,
      record: rec ? (id, name) => () => rec(id, name).then(savedText) : null,
    };
  }
  const get = (path: string, name: string): Download => async () => {
    const q = home.as ? `?${new URLSearchParams({ as: home.as })}` : "";
    const headers: Record<string, string> = home.key && !home.as ? { "X-Oxbot-Key": home.key } : {};
    let r: Response;
    try {
      r = await home.fetch(`${path}${q}`, { headers, cache: "no-store" });
    } catch {
      throw new Error("The file couldn't be downloaded: oxbot isn't reachable.");
    }
    if (!r.ok) throw new Error((await r.text().catch(() => "")) || "The file couldn't be downloaded.");
    home.save(await r.blob(), name);
    return "Saved to Downloads";
  };
  return {
    chatFile: (bot, seq, id, name) => get(`/download/files/${encodeURIComponent(bot)}/${seq}/${encodeURIComponent(id)}`, name),
    record: (id, name) => get(`/download/records/${id}`, name),
  };
}

/** Saves `blob` as a web download named `name`. */
export function saveBlob(blob: Blob, name: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.rel = "noopener";
  a.style.display = "none";
  document.body.appendChild(a);
  a.click();
  a.remove();
  // Long enough for the download to start.
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}

/** The name a record is saved under: its title with its file's extension
 *  ("Dog by the window.jpg"), or the file's own name when it has no title.
 *  Characters a file name can't hold become spaces. */
export function recordFileName(title: string, name: string): string {
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot) : "";
  const base = title.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 120);
  return base ? `${base}${ext}` : name;
}
