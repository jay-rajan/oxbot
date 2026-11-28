import { describe, expect, it } from "vitest";
import { added } from "./catalog";

describe("Explore", () => {
  it("knows a bot the family already has, whatever the case", () => {
    expect(added("Homework Tutor", ["homework tutor ", "Movie finder"])).toBe(true);
    expect(added("Movie Night", ["Movie finder"])).toBe(false);
  });
});
