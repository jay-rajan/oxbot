// Settings → Notifications: what it shows for each permission and person,
// and that it reads from accounts and saves each switch as it's turned.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { PushBridge, PushPermission, PushSwitches } from "../../web/address";
import { EMPTY_VIEW, loadPush, NotificationsView, type PushView, savePush } from "./NotificationsTab";

const ALL_ON: PushSwitches = { all: true, results: true, asks: true, kids: true };

function show(view: PushView, admin = false): string {
  const noop = () => {};
  return renderToStaticMarkup(createElement(NotificationsView, { view, admin, onToggle: noop, onAsk: noop, onOpenSettings: noop, onRetry: noop }));
}

/** The switch with this id: its whole <input>. */
function input(html: string, id: string): string {
  return html.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`))?.[0] ?? "";
}

function bridge(over: Partial<PushBridge> = {}, permission: PushPermission = "granted"): PushBridge {
  return {
    state: vi.fn(async () => ({ permission, cloud: true })),
    ask: vi.fn(async () => "granted" as const),
    openSettings: vi.fn(async () => {}),
    settings: vi.fn(async (change?: Partial<PushSwitches>) => ({ ...ALL_ON, ...change })),
    onTap: () => () => {},
    ...over,
  };
}

describe("Settings → Notifications", () => {
  it("shows the four switches to an administrator, with Kids' messages", () => {
    const html = show({ permission: "granted", switches: ALL_ON, error: null }, true);
    for (const words of ["Notifications", "Scheduled results", "OKs and sign-ins", "Kids&#x27; messages"]) expect(html).toContain(words);
    expect(input(html, "pushKids")).toContain("checked");
  });

  it("hides Kids' messages from everyone else", () => {
    const html = show({ permission: "granted", switches: ALL_ON, error: null }, false);
    expect(html).not.toContain("pushKids");
    expect(html).toContain("pushResults");
  });

  it("says when the phone's settings turned them off, with a way there", () => {
    const html = show({ permission: "denied", switches: ALL_ON, error: null });
    expect(html).toContain("turned off for Oxbot Family in this phone&#x27;s settings");
    expect(html).toContain('id="pushOpenSettings"');
    expect(html).not.toContain('id="pushAsk"');
  });

  it("offers to turn them on when the phone hasn't been asked", () => {
    const html = show({ permission: "prompt", switches: ALL_ON, error: null });
    expect(html).toContain('id="pushAsk"');
    expect(html).not.toContain('id="pushDenied"');
  });

  it("allowed: no banner", () => {
    const html = show({ permission: "granted", switches: ALL_ON, error: null });
    expect(html).not.toContain('id="pushDenied"');
    expect(html).not.toContain('id="pushPrompt"');
  });

  it("can't be changed until accounts has said, and everything off greys the rest", () => {
    expect(input(show(EMPTY_VIEW), "pushAll")).toContain("disabled");
    const off = show({ permission: "granted", switches: { ...ALL_ON, all: false }, error: null }, true);
    expect(input(off, "pushAll")).not.toContain("disabled");
    expect(input(off, "pushAll")).not.toContain("checked");
    for (const id of ["pushResults", "pushAsks", "pushKids"]) expect(input(off, id)).toContain("disabled");
  });

  it("reads the permission and the switches when it opens", async () => {
    const push = bridge({ settings: vi.fn(async () => ({ ...ALL_ON, results: false })) }, "denied");
    expect(await loadPush(push)).toEqual({ permission: "denied", switches: { ...ALL_ON, results: false }, error: null });
    expect(push.settings).toHaveBeenCalledWith();
  });

  it("says why when accounts can't be read, with Try again", async () => {
    const push = bridge({ settings: vi.fn(async () => Promise.reject("oxbot's service doesn't send notifications yet.")) });
    const view = await loadPush(push);
    expect(view.switches).toBeNull();
    const html = show(view);
    expect(html).toContain("oxbot&#x27;s service doesn&#x27;t send notifications yet.");
    expect(html).toContain('id="pushRetry"');
  });

  it("saves a switch as it's turned: shown at once, then as accounts answers", async () => {
    const push = bridge();
    const shown: PushView[] = [];
    const view: PushView = { permission: "granted", switches: ALL_ON, error: null };
    const done = await savePush(push, view, "asks", false, (v) => shown.push(v));
    expect(push.settings).toHaveBeenCalledWith({ asks: false });
    expect(shown[0]?.switches?.asks).toBe(false);
    expect(done.switches).toEqual({ ...ALL_ON, asks: false });
  });

  it("puts a switch back, with why, if accounts refuses", async () => {
    const push = bridge({ settings: vi.fn(async () => Promise.reject("Can't reach oxbot's service.")) });
    const view: PushView = { permission: "granted", switches: ALL_ON, error: null };
    const done = await savePush(push, view, "all", false, () => {});
    expect(done.switches).toEqual(ALL_ON);
    expect(done.error).toBe("Couldn't save: Can't reach oxbot's service.");
  });
});
