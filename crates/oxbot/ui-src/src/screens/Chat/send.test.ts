import { describe, expect, it } from "vitest";
import type { App } from "../../app/context";
import type { ClientMsg } from "../../net/protocol";
import { createStore, local } from "../../state/store";
import { sendMessage, sendWhenAwake } from "./actions";

/** A phone app on bot `cal`, connected, with a photo uploading in the box. */
function setup() {
  const store = createStore();
  store.dispatch({ kind: "status", status: "open" });
  store.dispatch(local("ui/select", { bot: "cal" }));
  store.dispatch(local("chat/input", { text: "lunch" }));
  store.dispatch(local("chat/addChip", { chip: { bot: "cal", name: "lunch.jpg", size: 9, state: "uploading", progress: 0.5, att: null, error: "", ai: true } }));
  const sent: ClientMsg[] = [];
  const toasts: string[] = [];
  const app = {
    store,
    dispatch: store.dispatch,
    phone: { homeComputer: "home" },
    send: (m: ClientMsg) => {
      sent.push(m);
      return true;
    },
    toast: (t: string) => toasts.push(t),
    wake: () => {},
  } as unknown as App;
  // As main.tsx does: every change of the store may send a held message.
  store.subscribe(() => sendWhenAwake(app, "open"));
  const chipKey = () => store.getState().chat.drafts.cal?.[0]?.key ?? 0;
  return { store, app, sent, toasts, chipKey };
}

describe("Send while a file is still uploading", () => {
  it("goes by itself once the file is up, without pressing Send again", () => {
    const { store, app, sent, chipKey } = setup();
    sendMessage(app);
    expect(sent).toEqual([]);
    store.dispatch(local("chat/chip", { bot: "cal", key: chipKey(), patch: { state: "ready", att: { id: "f1" } } }));
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({ type: "send", bot: "cal", text: "lunch", files: ["f1"], ai_files: ["f1"] });
  });

  it("isn't sent without a file that failed to upload", () => {
    const { store, app, sent, toasts, chipKey } = setup();
    sendMessage(app);
    store.dispatch(local("chat/chip", { bot: "cal", key: chipKey(), patch: { state: "error", error: "too big" } }));
    expect(sent).toEqual([]);
    expect(toasts.at(-1)).toMatch(/didn't upload/);
    expect(store.getState().chat.input).toBe("lunch");
  });
});

describe("who reads a file goes by the plan, not a switch on each file", () => {
  const ready = (aiOff: boolean) => {
    const { store, app, sent, chipKey } = setup();
    store.dispatch({ kind: "server", msg: { type: "profile", ai_off: aiOff } as never });
    store.dispatch(local("chat/chip", { bot: "cal", key: chipKey(), patch: { state: "ready", att: { id: "f1" }, ai: undefined } }));
    sendMessage(app);
    return sent[0];
  };
  it("on Premium the bot reads every file", () => {
    expect(ready(false)).toMatchObject({ files: ["f1"], ai_files: ["f1"] });
  });
  it("on the Family Planner (no AI) none is read", () => {
    expect(ready(true)).toMatchObject({ files: ["f1"], ai_files: [] });
  });
});
