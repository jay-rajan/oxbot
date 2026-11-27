import { describe, expect, it } from "vitest";
import { Held } from "./held";

describe("Held", () => {
  it("holds changes and asks, not live-only messages, and gives them back in order", () => {
    const held = new Held();
    expect(held.hold({ type: "get_profile" } as never)).toBe("ask");
    expect(held.hold({ type: "add_person", name: "Ammu" } as never)).toBe("change");
    expect(held.hold({ type: "get_profile" } as never)).toBe("ask");
    expect(held.hold({ type: "dictate", on: true } as never)).toBeNull();
    expect(held.hold({ type: "open_bot", bot: "b" } as never)).toBeNull();
    expect(held.changes()).toBe(1);
    expect(held.take().map((m) => m.type)).toEqual(["get_profile", "add_person"]);
    expect(held.take()).toEqual([]);
    expect(held.changes()).toBe(0);
  });
});
