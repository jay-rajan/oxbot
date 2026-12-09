import { describe, expect, it } from "vitest";
import type { UsageAlert } from "../net/protocol";
import { alertKey, pickUsageToast } from "./usage";

const alert = (limit: string, level: number, resets = 2_000_000, used = level / 100): UsageAlert =>
  ({ limit, level, resets_at_ms: resets, used, message: `${limit} at ${level}%` }) as UsageAlert;

describe("usage alerts as toasts", () => {
  const now = 1_000_000;
  it("says the highest new one, once, and counts the rest as shown with it", () => {
    const a = [alert("spend", 90), alert("bot:x", 100)];
    const first = pickUsageToast(a, [], now);
    expect(first.say?.limit).toBe("bot:x");
    expect(first.shown.sort()).toEqual(a.map(alertKey).sort());
    expect(pickUsageToast(a, first.shown, now).say).toBeNull();
  });
  it("says it again at a higher level, or in a new window", () => {
    const shown = pickUsageToast([alert("spend", 90)], [], now).shown;
    expect(pickUsageToast([alert("spend", 100)], shown, now).say?.level).toBe(100);
    expect(pickUsageToast([alert("spend", 90, 3_000_000)], shown, now).say).not.toBeNull();
  });
  it("leaves out a window that's over, and forgets keys of alerts that went", () => {
    expect(pickUsageToast([alert("spend", 90, now - 1)], [], now).say).toBeNull();
    const old = alertKey(alert("gone", 90));
    expect(pickUsageToast([alert("spend", 90)], [old], now).shown).not.toContain(old);
  });
});
