import { describe, expect, it } from "vitest";
import { PHONE_STEPS, STEPS, TOUR_DUE, takeTourDue } from "./Tour";

function store(start: Record<string, string>) {
  const m = new Map(Object.entries(start));
  return { getItem: (k: string) => m.get(k) ?? null, removeItem: (k: string) => void m.delete(k) };
}

describe("the tour", () => {
  it("shows once after a pairing, then not again", () => {
    const s = store({ [TOUR_DUE]: "1" });
    expect(takeTourDue(s)).toBe(true);
    expect(takeTourDue(s)).toBe(false);
    expect(takeTourDue(store({}))).toBe(false);
  });
  it("is short: a welcome and a handful of steps", () => {
    for (const steps of [STEPS, PHONE_STEPS]) {
      expect(steps.length).toBeLessThanOrEqual(6);
      expect(steps[0]?.target).toBeUndefined();
    }
  });
});
