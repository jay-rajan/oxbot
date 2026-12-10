import { describe, expect, it } from "vitest";
import type { NetRow, NetTotals, ServerMsg } from "../net/protocol";
import { activityReducer, initialActivity } from "./activity";
import { local } from "./store";

const server = (msg: ServerMsg) => ({ kind: "server", msg }) as const;
const totals: NetTotals = { today_rows: 1, today_up: 10, today_down: 20, today_cost_usd: 0 };
function row(id: number): NetRow {
  return { id, ts_ms: id, kind: "ai", who: "Recipes", bot: null, person: null, host: "openrouter.ai", label: "", bytes_up: 1, bytes_down: 2, cost_usd: null, swapped: {}, ms: 100, outcome: "ok", other_hosts: 0, count: 1 };
}

describe("activity", () => {
  it("opens Schedules on its own page, and Plans on Bots", () => {
    expect(activityReducer(initialActivity, local("ui/open", { dialog: "settings", arg: "setSchedules" }))).toMatchObject({ tab: "setScheduled", part: "setSchedules" });
    expect(activityReducer(initialActivity, local("ui/open", { dialog: "settings", arg: "setTaskPlans" }))).toMatchObject({ tab: "setBots", part: "setTaskPlans" });
  });

  it("opens on a named page, or a part's page at that part, else where it was left", () => {
    let s = activityReducer(initialActivity, local("ui/open", { dialog: "settings", arg: "setSignins" }));
    expect(s).toMatchObject({ tab: "setBots", part: "setSignins" });
    s = activityReducer(s, local("ui/open", { dialog: "settings" }));
    expect(s.tab).toBe("setBots");
    s = activityReducer(s, local("ui/open", { dialog: "report", arg: "setPeople" }));
    expect(s.tab).toBe("setBots");
    s = activityReducer(s, local("activity/tab", { tab: "nope" }));
    expect(s.tab).toBe("setBots");
    s = activityReducer(s, local("activity/tab", { tab: "setPlan" }));
    expect(s).toMatchObject({ tab: "setPlan", part: null });
    s = activityReducer(s, local("ui/open", { dialog: "settings", arg: "setGeneral" }));
    expect(s).toMatchObject({ tab: "setGeneral", part: null });
  });

  it("addDevice opens People with the form, and a code replaces the form", () => {
    let s = activityReducer({ ...initialActivity, pairWhy: "x" }, local("ui/open", { dialog: "settings", arg: "addDevice" }));
    expect(s).toMatchObject({ tab: "setFamily", part: "setPeople", pairFormOpen: true, pairWhy: null });
    s = activityReducer(s, server({ type: "pairing", person: "Jay", code: "AAAA-BBBB", link: "", qr_svg: "", expires_ms: 0 }));
    expect(s.pairFormOpen).toBe(false);
  });

  it("toggles a person's row", () => {
    let s = activityReducer(initialActivity, local("activity/person", { name: "Jay" }));
    expect(s.personOpen).toBe("Jay");
    s = activityReducer(s, local("activity/person", { name: "Jay" }));
    expect(s.personOpen).toBeNull();
  });

  it("keeps the net log: a fresh page replaces, an older one appends", () => {
    let s = activityReducer(initialActivity, server({ type: "net_log", rows: [row(3), row(2)], totals, more: true, bot_usage: [] }));
    expect(s.net.rows.map((r) => r.id)).toEqual([3, 2]);
    s = activityReducer(s, local("activity/netOlder"));
    s = activityReducer(s, server({ type: "net_log", rows: [row(1)], totals, more: false, bot_usage: [] }));
    expect(s.net.rows.map((r) => r.id)).toEqual([3, 2, 1]);
    expect(s.net.more).toBe(false);
    expect(s.net.askingOlder).toBe(false);
    s = activityReducer(s, server({ type: "net_log", rows: [row(4)], totals, more: false, bot_usage: [] }));
    expect(s.net.rows.map((r) => r.id)).toEqual([4]);
  });

  it("keeps each bot's AI use from the latest reply", () => {
    const use = { bot: "shop", name: "Shop", requests: 2, prompt_tokens: 60_000, cached_tokens: 54_000, completion_tokens: 20, cost_usd: 0 };
    let s = activityReducer(initialActivity, server({ type: "net_log", rows: [], totals, more: false, bot_usage: [use] }));
    expect(s.net.botUsage).toEqual([use]);
    s = activityReducer(s, server({ type: "net_log", rows: [], totals, more: false, bot_usage: [] }));
    expect(s.net.botUsage).toEqual([]);
  });

  it("a chip starts over; a row opens and closes", () => {
    let s = activityReducer(initialActivity, server({ type: "net_log", rows: [row(1)], totals, more: false, bot_usage: [] }));
    s = activityReducer(s, local("activity/netToggle", { id: 1 }));
    expect(s.net.open).toBe(1);
    s = activityReducer(s, local("activity/netKind", { netKind: "ai" }));
    expect(s.net).toMatchObject({ kind: "ai", rows: [], totals: null, open: null });
  });

  it("ignores what isn't for it", () => {
    expect(activityReducer(initialActivity, local("ui/select", { bot: "x" }))).toBe(initialActivity);
    expect(activityReducer(initialActivity, server({ type: "profiles_changed" }))).toBe(initialActivity);
  });
});
