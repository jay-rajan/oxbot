import { describe, expect, it } from "vitest";
import { CACHE_KEY, forgetCache, loadCache, restore, snapshot } from "./cache";
import { newBotChat } from "./chat";
import { initialState, type State } from "./store";

function mem() {
  const m = new Map<string, string>();
  return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v), removeItem: (k: string) => void m.delete(k), m };
}

const event = (seq: number) => ({ bot: "trip", seq, ts: 0, kind: "message", text: `m${seq}` }) as never;

function sample(): State {
  const s = initialState;
  const chat = { ...newBotChat(), events: Array.from({ length: 80 }, (_, i) => event(i + 1)), lastSeq: 80, firstSeq: 1, subscribed: true, busy: true };
  return {
    ...s,
    bots: { ...s.bots, order: ["trip"], byId: { trip: { id: "trip", name: "Trip" } as never } },
    calendar: { ...s.calendar, from: "2026-11-30", to: "2026-12-06", events: [{ id: 1 } as never], view: "month" },
    meals: { ...s.meals, groceries: [{ id: 2 } as never], loaded: true },
    notes: { ...s.notes, notes: [{ id: 3 } as never], loaded: true },
    chat: { ...s.chat, bots: { trip: chat, gone: { ...newBotChat(), events: [event(1)], lastSeq: 1 } } },
  };
}

describe("the data kept on the phone", () => {
  it("opens on what was last seen", () => {
    const back = restore(JSON.parse(JSON.stringify(snapshot(sample()))));
    expect(back.bots.order).toEqual(["trip"]);
    expect(back.calendar.events).toHaveLength(1);
    expect(back.meals.groceries).toHaveLength(1);
    expect(back.notes.loaded).toBe(true);
    // Only what the home sent: the view picked on screen isn't kept.
    expect(back.calendar.view).toBe(initialState.calendar.view);
  });
  it("keeps the latest of each chat, to catch up from its last message", () => {
    const b = restore(snapshot(sample())).chat.bots.trip;
    expect(b?.events).toHaveLength(60);
    expect(b?.lastSeq).toBe(80);
    expect(b?.firstSeq).toBe(21);
    expect(b?.hasOlder).toBe(true);
    // Not following or busy until the home says so.
    expect(b?.subscribed).toBe(false);
    expect(b?.busy).toBe(false);
  });
  it("keeps only each chat's newest page picture", () => {
    const s = sample();
    const shot = (seq: number) => ({ bot: "trip", seq, ts_ms: 0, kind: "page_shot", url: "https://ixl.com", title: "IXL", image: `data:image/jpeg;base64,${seq}` }) as never;
    const trip = s.chat.bots.trip;
    if (!trip) throw new Error("no chat");
    const events = [...trip.events.slice(0, 77), shot(78), event(79), shot(80)];
    const kept = snapshot({ ...s, chat: { ...s.chat, bots: { trip: { ...trip, events } } } }).chat.trip?.events ?? [];
    const shots = kept.filter((e) => e.kind === "page_shot") as Array<{ seq: number; image: string }>;
    expect(shots.map((e) => [e.seq, e.image])).toEqual([
      [78, ""],
      [80, "data:image/jpeg;base64,80"],
    ]);
  });
  it("drops chats of bots no longer there", () => {
    expect(restore(snapshot(sample())).chat.bots.gone).toBeUndefined();
  });
  it("is forgotten, and copes with nothing or junk kept", () => {
    const st = mem();
    expect(loadCache(st)).toBeUndefined();
    st.setItem(CACHE_KEY, "{not json");
    expect(loadCache(st)).toBeUndefined();
    st.setItem(CACHE_KEY, JSON.stringify(snapshot(sample())));
    expect(loadCache(st)?.bots.order).toEqual(["trip"]);
    forgetCache(st);
    expect(st.m.has(CACHE_KEY)).toBe(false);
  });
});
