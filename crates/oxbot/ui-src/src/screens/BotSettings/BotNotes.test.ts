import { describe, expect, it } from "vitest";
import { noteSub } from "./BotNotes";

describe("bot notes", () => {
  it("says where an unchecked note was learned", () => {
    const at = new Date(2026, 10, 23).getTime();
    const day = new Date(at).toLocaleDateString([], { month: "short", day: "numeric" });
    expect(noteSub({ id: 1, text: "x", added_ms: at, source: null })).toBe(day);
    expect(noteSub({ id: 2, text: "x", added_ms: at, source: "walmart.ca" })).toBe(`${day} · learned from walmart.ca, not checked`);
  });
});
