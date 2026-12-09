import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { updatingSign } from "./updating";

describe("Updating…", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());
  const make = () => {
    const seen: boolean[] = [];
    const sign = updatingSign((on) => seen.push(on), { afterOpenMs: 2500, atMostMs: 10_000 });
    return { seen, sign };
  };
  it("goes a moment after the connection opens", () => {
    const { seen, sign } = make();
    sign.updates(false);
    sign.status(true, true);
    vi.advanceTimersByTime(2600);
    expect(seen).toEqual([true, false]);
  });
  it("never stays longer than its cap, even if the home never answers", () => {
    const { seen, sign } = make();
    sign.updates(false);
    vi.advanceTimersByTime(9_000);
    expect(seen).toEqual([true]);
    vi.advanceTimersByTime(1_500);
    expect(seen.at(-1)).toBe(false);
  });
});
