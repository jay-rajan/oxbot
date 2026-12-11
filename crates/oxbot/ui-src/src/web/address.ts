// The browser side of connecting: the key in the page's address, and the
// phone app's bridge. Browser-only, so it stays out of net/ and state/.

/** What the phone app (a paired device) gives the page: it carries the
 *  connection to the home computer itself, encrypted and checked. */
export interface DeviceBridge {
  /** `wake: false` leaves a home computer that sleeps asleep (the socket
   *  says "asleep" instead); a phone app made before this always wakes it. */
  socket(opts?: { wake: boolean }): WebSocket;
  homeComputer?: string;
  /** The person this phone is paired as. */
  person?: string;
  /** Brings the phone's copies of the family's Records up to date (a phone
   *  app made before Records were kept on phones has none). */
  syncRecords?(opts?: { wake: boolean }): Promise<void>;
  /** Hears `done` of `total` while Records are copied to this phone;
   *  returns a stop function. A phone app made before this has none. */
  onRecordsSync?(fn: (done: number, total: number) => void): () => void;
  /** Opens record `id`, from the phone's copy, in the phone's own app. */
  openRecord?(id: number): Promise<void>;
  /** Downloads record `id`: into Android's Downloads folder, or an
   *  iPhone's Save to Files. Says where it went: "downloads", "shared"
   *  (the share sheet, on an Android before 10) or "files". A phone app
   *  made before this has none. */
  downloadRecord?(id: number, name?: string): Promise<string>;
  /** A file sent in bot `bot`'s chat (message `seq`, file `id`), whole, as
   *  base64: a photo to show full screen. A phone app made before this has
   *  none. */
  chatFile?(bot: string, seq: number, id: string, name: string): Promise<string>;
  /** The same file in the phone's own viewer, which saves or shares it. */
  openChatFile?(bot: string, seq: number, id: string, name: string): Promise<void>;
  /** The same file downloaded, as `downloadRecord`. A phone app made
   *  before this has none. */
  downloadChatFile?(bot: string, seq: number, id: string, name: string): Promise<string>;
  /** Sends a file for the next message to `bot` over the phone's link: the
   *  home computer's answer (the attachment, JSON), or a refusal in plain
   *  words. A phone app made before this has none. */
  upload?(bot: string, name: string, file: Blob): Promise<string>;
  /** Signs this phone out of the home computer (it's unpaired there; the
   *  person's chats stay) and goes back to the app's start screen. Refuses
   *  in plain words. A phone app made before this has none. */
  signOut?(): Promise<void>;
  /** This phone app's own version (the store's, e.g. "1.0.2"). A phone app
   *  made before this has none. */
  appVersion?(): Promise<string>;
  /** A newer version in the phone's store (Google Play, the App Store), and
   *  updating to it. A phone app made before this has none. */
  appUpdate?: {
    check(): Promise<{ available: boolean; version?: string | null }>;
    start(): Promise<void>;
  };
  /** Deletes the family and everything it has in the cloud (its owner,
   *  having typed `confirm`), then goes back to the start screen. Refuses
   *  in plain words. A phone app made before this has none. */
  deleteFamily?(confirm: string): Promise<void>;
  /** Push notifications, for a family's cloud home. A phone app made
   *  before this has none. */
  push?: PushBridge;
  /** The camera and photos (a phone app from 1.0.5 on). */
  media?: MediaBridge;
  /** The microphone, for talking instead of typing (a phone app from 1.0.6
   *  on). Only ever while the app is open and in front. */
  speech?: SpeechBridge;
}

/** What the microphone hears: the words so far, the last words, and that
 *  it stopped ("end", always last). */
export interface Heard {
  event: "ready" | "partial" | "final" | "end";
  text?: string;
}

export interface SpeechBridge {
  /** Whether the phone lets the app use the microphone. */
  state(): Promise<MediaPermission>;
  /** Asks the phone's question (the first time it's tapped). */
  ask(): Promise<MediaPermission>;
  /** Listens until the person stops talking, or `stop`; `again` (after a
   *  pause, not a tap) keeps the phone's start chime quiet. */
  listen(onHeard: (h: Heard) => void, lang?: string, again?: boolean): Promise<void>;
  stop(): Promise<void>;
  /** The app's page in the phone's settings, to turn it on. */
  openSettings(): Promise<void>;
}

/** Where the camera or photos stand for the app ("while using the app"). */
export type MediaPermission = "granted" | "denied" | "prompt" | "unavailable";

export interface MediaBridge {
  state(): Promise<{ camera: MediaPermission; photos: MediaPermission }>;
  /** Asks the phone's questions not answered yet; where they stand after. */
  ask(): Promise<{ camera: MediaPermission; photos: MediaPermission }>;
  /** Opens the app's page in the phone's settings. */
  openSettings(): Promise<void>;
}

/** Whether the phone lets the app show notifications: "prompt" if it
 *  hasn't been asked (asking shows the phone's question), "unavailable"
 *  where there are none (a build without them). */
export type PushPermission = "granted" | "denied" | "prompt" | "unavailable";

/** What a phone is told about, kept by accounts for this phone. */
export interface PushSwitches {
  all: boolean;
  results: boolean;
  asks: boolean;
  kids: boolean;
}

export interface PushBridge {
  /** The phone's permission, and whether this home sends notifications
   *  at all (`cloud`: a family's cloud home; a Mac home doesn't). */
  state(): Promise<{ permission: PushPermission; cloud: boolean }>;
  /** Asks the phone's own question (once; after that it answers where it
   *  stands). Allowed, the phone starts getting notifications. */
  ask(): Promise<PushPermission>;
  /** Opens the phone's notification settings for this app. */
  openSettings(): Promise<void>;
  /** This phone's switches, from accounts; `change` saves those first.
   *  Refuses in plain words. */
  settings(change?: Partial<PushSwitches>): Promise<PushSwitches>;
  /** Hears taps on notifications: the bot's id and what kind ("result",
   *  "ask", "kid"). Returns a stop function. */
  onTap(fn: (bot: string, kind: string) => void): () => void;
}

declare global {
  interface Window {
    oxbotDevice?: DeviceBridge;
    /** The same bridge from a phone app made before the rename to "device". */
    oxbotGate?: { socket: () => WebSocket; farm?: string; person?: string };
  }
}

/** The phone app's bridge, from this app or one made before the rename. */
export function deviceBridge(w: Window): DeviceBridge | undefined {
  if (w.oxbotDevice) return w.oxbotDevice;
  const old = w.oxbotGate;
  if (!old) return undefined;
  return { socket: old.socket, ...(old.farm ? { homeComputer: old.farm } : {}), ...(old.person ? { person: old.person } : {}) };
}

/** Storage the key is kept in for this window only. */
export interface KeyStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

const KEY_ITEM = "oxbotHomeComputerKey";
/** Where tabs opened before the rename keep the key. */
const OLD_KEY_ITEM = "oxbotFarmKey";
const KEY_IN_HASH = /(?:^#|&)k=([0-9a-f]{32,})/;

/**
 * The home computer's key: oxbot opens its own window with `#k=…`, and only
 * a page that shows it counts as the home computer. Kept for this window
 * only (sessionStorage), and taken out of the address bar so it isn't
 * copied along with the link.
 */
export function takeKey(
  loc: { hash: string; pathname: string; search: string },
  storage: KeyStorage | null,
  replaceUrl: (url: string) => void,
): string {
  try {
    const m = KEY_IN_HASH.exec(loc.hash);
    if (m?.[1]) {
      storage?.setItem(KEY_ITEM, m[1]);
      replaceUrl(loc.pathname + loc.search);
      return m[1];
    }
    return storage?.getItem(KEY_ITEM) ?? storage?.getItem(OLD_KEY_ITEM) ?? "";
  } catch {
    // Storage blocked: the key works until this page reloads.
    return KEY_IN_HASH.exec(loc.hash)?.[1] ?? "";
  }
}

/** This window's sessionStorage, or null where it's blocked. */
export function sessionStore(): KeyStorage | null {
  try {
    return window.sessionStorage;
  } catch {
    return null;
  }
}
