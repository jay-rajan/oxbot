import { describe, expect, it } from "vitest";
import { addedText } from "./catalog";

describe("Explore", () => {
  it("knows a bot the family already has, whatever the case", () => {
    expect(addedText([])).toBe("");
    expect(addedText(["Divit's Planner"])).toBe("Added as Divit's Planner");
    expect(addedText(["A", "B"])).toBe("Added as A and B");
    expect(addedText(["A", "B", "C", "D"])).toBe("Added as A, B and 2 more");
  });
});
