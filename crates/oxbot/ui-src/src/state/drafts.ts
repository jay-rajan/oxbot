// What was typed in each bot's message box and not sent, kept on this
// device: switching bots, or closing the app, never loses it, and it's
// only ever back in its own bot's box.
import type { Store } from "./store";
import { local } from "./store";

export const DRAFTS_KEY = "oxbot.drafts";
/** At most this many bots' drafts, each at most this long. */
const MOST = 50;
const LONGEST = 8000;

type Storage_ = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/** The drafts as kept: the other bots' and the open one's box. */
export function draftsOf(texts: Readonly<Record<string, string>>, current: string | null, input: string): Record<string, string> {
  const all: Record<string, string> = { ...texts };
  if (current) {
    if (input.trim()) all[current] = input;
    else delete all[current];
  }
  const kept = Object.entries(all)
    .filter(([, t]) => typeof t === "string" && t.trim())
    .slice(-MOST)
    .map(([bot, t]) => [bot, t.slice(0, LONGEST)] as const);
  return Object.fromEntries(kept);
}

/** Loads the kept drafts, then keeps them as they change. */
export function keepDrafts(store: Store, storage: Storage_ | undefined): () => void {
  if (!storage) return () => {};
  try {
    const kept = JSON.parse(storage.getItem(DRAFTS_KEY) ?? "{}") as unknown;
    if (kept && typeof kept === "object") {
      const texts = Object.fromEntries(Object.entries(kept as Record<string, unknown>).filter((e): e is [string, string] => typeof e[1] === "string"));
      store.dispatch(local("chat/texts", { texts }));
    }
  } catch {
    // Unreadable: start without.
  }
  let last = "";
  let timer: ReturnType<typeof setTimeout> | undefined;
  const write = () => {
    timer = undefined;
    const c = store.getState().chat;
    const text = JSON.stringify(draftsOf(c.texts, c.current, c.input));
    if (text === last) return;
    last = text;
    try {
      if (text === "{}") storage.removeItem(DRAFTS_KEY);
      else storage.setItem(DRAFTS_KEY, text);
    } catch {
      // Full or off: drafts last until the app closes.
    }
  };
  let was = store.getState().chat;
  return store.subscribe(() => {
    const c = store.getState().chat;
    if (c.texts === was.texts && c.input === was.input && c.current === was.current) return;
    was = c;
    clearTimeout(timer);
    timer = setTimeout(write, 400);
  });
}
