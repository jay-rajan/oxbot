import { describe, expect, it } from "vitest";
import { shortName } from "./names";

describe("shortName", () => {
  const home = ["Jayadev Rajan", "Akhila Madhu Kumar", "Divit Jayadev", "Divit Kumar"];
  it("shows the first name", () => {
    expect(shortName("Akhila Madhu Kumar", home)).toBe("Akhila");
    expect(shortName("Jayadev Rajan", home)).toBe("Jayadev");
  });
  it("keeps the whole name when two share a first name", () => {
    expect(shortName("Divit Jayadev", home)).toBe("Divit Jayadev");
  });
  it("leaves one-word names and others' names (a bot's) whole", () => {
    expect(shortName("Leo", [...home, "Leo"])).toBe("Leo");
    expect(shortName("Meal Plan", home)).toBe("Meal Plan");
  });
});
