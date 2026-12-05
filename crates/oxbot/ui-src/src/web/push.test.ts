import { describe, expect, it, vi } from "vitest";
import type { BotInfo, ServerMsg } from "../net/protocol";
import { createStore, local } from "../state/store";
import { offerAnswered, offerDue, openFromPush } from "./push";

function withBots(...ids: string[]) {
  const store = createStore();
  const bots = ids.map((id) => ({ id, name: id, central: false }) as unknown as BotInfo);
  store.dispatch({ kind: "server", msg: { type: "bots", bots } as unknown as ServerMsg });
  return store;
}

describe("a tapped notification", () => {
  it("opens its bot's chat, closing what's open, and connects", () => {
    const store = withBots("study", "trip");
    store.dispatch(local("ui/open", { dialog: "settings" }));
    const wake = vi.fn();
    openFromPush({ store, dispatch: store.dispatch, wake }, "trip");
    expect(store.getState().ui.current).toBe("trip");
    expect(store.getState().ui.dialog).toBeNull();
    expect(wake).toHaveBeenCalled();
  });

  it("a bot not listed yet opens as soon as it is", () => {
    const store = createStore();
    openFromPush({ store, dispatch: store.dispatch, wake: () => {} }, "study");
    expect(store.getState().ui.pendingSelect).toBe("study");
  });
});

describe("the offer of notifications", () => {
  it("is made until it's answered, then never again", () => {
    const kept = new Map<string, string>();
    const storage = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) };
    expect(offerDue(storage)).toBe(true);
    offerAnswered(storage);
    expect(offerDue(storage)).toBe(false);
  });
});
