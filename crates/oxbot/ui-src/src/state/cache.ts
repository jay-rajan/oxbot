// The family's data kept on this device: the bots, people, Calendar, Meal
// Plan, Groceries, Records, each bot's page and the latest of each chat, as
// the home last sent them. The app opens on it straight away (a sleeping
// cloud home isn't woken just to look), and what the home sends updates it
// in place: a chat catches up from its last message, each list is replaced
// when it comes. Forgotten when the phone pairs with a family (the first
// screen clears it) or signs out.
import { initialState, type State, type Store } from "./store";
import { newBotChat } from "./chat";

export const CACHE_KEY = "oxbotCache.v1";
/** The latest messages kept per chat: older ones load from the home. */
const CHAT_KEEP = 60;
/** How long after a change before it's written (changes come in bursts). */
const WRITE_AFTER_MS = 1500;

type ChatCopy = { events: State["chat"]["bots"][string]["events"]; lastSeq: number; firstSeq: number; hasOlder: boolean };

export interface Cached {
  v: 1;
  bots: Pick<State["bots"], "order" | "byId">;
  home: Pick<State["home"], "people" | "readyBots" | "botViews" | "profile" | "sections" | "placed">;
  calendar: Pick<State["calendar"], "from" | "to" | "events">;
  meals: Pick<State["meals"], "from" | "to" | "meals" | "groceries" | "loaded">;
  notes: Pick<State["notes"], "notes" | "loaded">;
  chat: Record<string, ChatCopy>;
}

/** What's kept of `s`. */
export function snapshot(s: State): Cached {
  const chat: Record<string, ChatCopy> = {};
  for (const [id, b] of Object.entries(s.chat.bots)) {
    if (!b.events.length || !s.bots.byId[id]) continue;
    // Only each chat's newest page picture is kept (the phone's store is
    // small); older ones' cards say so.
    const kept = b.events.slice(-CHAT_KEEP);
    let newest = -1;
    kept.forEach((e, i) => {
      if (e.kind === "page_shot") newest = i;
    });
    const events = kept.map((e, i) => (e.kind === "page_shot" && i !== newest && e.image ? { ...e, image: "" } : e));
    const trimmed = events.length < b.events.length;
    chat[id] = {
      events,
      lastSeq: b.lastSeq,
      firstSeq: trimmed ? (events[0]?.seq ?? b.firstSeq) : b.firstSeq,
      hasOlder: trimmed || b.hasOlder,
    };
  }
  const { people, readyBots, botViews, profile, sections, placed } = s.home;
  return {
    v: 1,
    bots: { order: s.bots.order, byId: s.bots.byId },
    home: { people, readyBots, botViews, profile, sections, placed },
    calendar: { from: s.calendar.from, to: s.calendar.to, events: s.calendar.events },
    meals: { from: s.meals.from, to: s.meals.to, meals: s.meals.meals, groceries: s.meals.groceries, loaded: s.meals.loaded },
    notes: { notes: s.notes.notes, loaded: s.notes.loaded },
    chat,
  };
}

/** The state to open on, from what was kept. */
export function restore(c: Cached, base: State = initialState): State {
  const bots: Record<string, State["chat"]["bots"][string]> = {};
  for (const [id, b] of Object.entries(c.chat)) bots[id] = { ...newBotChat(), ...b };
  return {
    ...base,
    bots: { ...base.bots, ...c.bots },
    home: { ...base.home, ...c.home },
    calendar: { ...base.calendar, ...c.calendar },
    meals: { ...base.meals, ...c.meals },
    notes: { ...base.notes, ...c.notes },
    chat: { ...base.chat, bots },
  };
}

type Storage_ = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The state kept on this device, if any (and readable). */
export function loadCache(storage: Storage_ | undefined): State | undefined {
  try {
    const text = storage?.getItem(CACHE_KEY);
    if (!text) return undefined;
    const c = JSON.parse(text) as Cached;
    return c && c.v === 1 ? restore(c) : undefined;
  } catch {
    return undefined;
  }
}

export function forgetCache(storage: Storage_ | undefined): void {
  try {
    storage?.removeItem(CACHE_KEY);
  } catch {
    // Nothing kept.
  }
}

/** Keeps the store's data on this device as it changes. */
export function keepCached(store: Store, storage: Storage_ | undefined): () => void {
  if (!storage) return () => {};
  let last = snapshotParts(store.getState());
  let timer: ReturnType<typeof setTimeout> | undefined;
  const write = () => {
    timer = undefined;
    try {
      storage.setItem(CACHE_KEY, JSON.stringify(snapshot(store.getState())));
    } catch {
      // Full or off: the app still works, it just opens empty next time.
    }
  };
  const off = store.subscribe(() => {
    const now = snapshotParts(store.getState());
    if (now.every((part, i) => part === last[i])) return;
    last = now;
    if (!timer) timer = setTimeout(write, WRITE_AFTER_MS);
  });
  const flush = () => {
    if (timer) {
      clearTimeout(timer);
      write();
    }
  };
  globalThis.addEventListener?.("pagehide", flush);
  globalThis.document?.addEventListener("visibilitychange", flush);
  return () => {
    off();
    flush();
    globalThis.removeEventListener?.("pagehide", flush);
    globalThis.document?.removeEventListener("visibilitychange", flush);
  };
}

/** The parts of the state that are kept (compared by reference). */
function snapshotParts(s: State): unknown[] {
  const h = s.home;
  return [s.bots.byId, s.bots.order, h.people, h.readyBots, h.botViews, h.profile, h.sections, h.placed, s.calendar.events, s.meals.meals, s.meals.groceries, s.notes.notes, s.chat.bots];
}
