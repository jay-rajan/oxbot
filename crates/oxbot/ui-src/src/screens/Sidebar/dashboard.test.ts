import { describe, expect, it } from "vitest";
import { tierName } from "./Dashboard";

describe("tierName", () => {
  it("names the plans Free, Pro and as given", () => {
    expect(tierName("Family Planner")).toBe("Free");
    expect(tierName("Premium")).toBe("Pro");
    expect(tierName("Premium trial · until Dec 14")).toBe("Pro");
    expect(tierName("Max")).toBe("Max");
  });
});
