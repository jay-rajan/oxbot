import { describe, expect, it } from "vitest";
import { guessAisle, splitItems } from "./meals";

describe("adding groceries by hand", () => {
  it("splits on lines and commas, once each", () => {
    expect(splitItems("milk, 2 dozen eggs\nbread, and bananas.\nMilk,,")).toEqual(["milk", "2 dozen eggs", "bread", "bananas"]);
  });
  it("guesses the aisle, or leaves it to Other", () => {
    expect(guessAisle("2 dozen eggs")).toBe("Dairy");
    expect(guessAisle("Paper towels")).toBe("Household");
    expect(guessAisle("bananas")).toBe("Produce");
    expect(guessAisle("birthday candles")).toBe("");
  });
});
