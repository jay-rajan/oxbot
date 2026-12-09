import { describe, expect, it } from "vitest";
import { withWords } from "./mic";

describe("the microphone's words", () => {
  it("go where the cursor was, with a space either side as needed", () => {
    expect(withWords("", "milk and eggs", "")).toBe("milk and eggs");
    expect(withWords("Add", "milk", "")).toBe("Add milk");
    expect(withWords("Add ", "milk", "please")).toBe("Add milk please");
    expect(withWords("Add", "", "please")).toBe("Addplease");
  });
});
