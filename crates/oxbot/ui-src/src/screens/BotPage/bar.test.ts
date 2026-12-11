import { describe, expect, it } from "vitest";
import { barLabel, barPlace } from "./BotPage";

describe("a page's bar, adding by hand", () => {
  it("adds to the open day of a plan, or today", () => {
    expect(barPlace("plan", {}, "2026-12-01")).toEqual({ day: "2026-12-01", label: "today" });
    expect(barPlace("calendar", { day: "2026-12-03", label: "Wed 3" }, "2026-12-01")).toEqual({ day: "2026-12-03", label: "Wed 3" });
    // A list beside the plan, open on its tab: added to that list.
    expect(barPlace("plan", { tab: 0, label: "Resources" }, "2026-12-01")).toEqual({ tab: 0, label: "Resources" });
  });
  it("adds to the open itinerary day, or tab, and says where", () => {
    const trip = barPlace("trail", { step: 1, label: "Day 2 · Kyoto" }, "2026-12-01");
    expect(trip).toEqual({ step: 1, label: "Day 2 · Kyoto" });
    expect(barLabel("trail", trip, "Itinerary")).toBe("Add to Day 2 · Kyoto…");
    expect(barLabel("cards", { tab: 0, label: "Open" }, "Claims")).toBe("Add to Open…");
  });
  it("writes a story a page at a time, and names the page otherwise", () => {
    expect(barLabel("reader", {}, "Stories")).toBe("Write a page…");
    expect(barLabel("checklist", {}, "To-do")).toBe("Add to To-do…");
  });
});
