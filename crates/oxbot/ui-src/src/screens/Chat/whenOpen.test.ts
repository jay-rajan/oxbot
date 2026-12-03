import { describe, expect, it } from "vitest";
import type { App } from "../../app/context";
import { createStore } from "../../state/store";
import { whenOpen } from "./actions";

function appWith(status: "open" | "asleep") {
  const store = createStore();
  store.dispatch({ kind: "status", status });
  return { app: { store } as unknown as App, store };
}

describe("a phone's upload waits for the home", () => {
  it("goes at once when connected", async () => {
    expect(await whenOpen(appWith("open").app)).toBe(true);
  });
  it("goes once a sleeping home has woken", async () => {
    const { app, store } = appWith("asleep");
    const p = whenOpen(app);
    store.dispatch({ kind: "status", status: "waking" });
    store.dispatch({ kind: "status", status: "open" });
    expect(await p).toBe(true);
  });
  it("gives up when waking fails", async () => {
    const { app, store } = appWith("asleep");
    const p = whenOpen(app);
    store.dispatch({ kind: "status", status: "waking" });
    store.dispatch({ kind: "status", status: "closed" });
    expect(await p).toBe(false);
  });
});
