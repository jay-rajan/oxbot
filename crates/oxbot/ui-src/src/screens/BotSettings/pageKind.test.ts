import { describe, expect, it } from "vitest";
import { layoutOf, PAGE_STYLES, pageKindText } from "./BotSettingsDialog";

describe("what a bot's page is", () => {
  it("says what it keeps and how it shows it, in plain words", () => {
    expect(pageKindText("Stories", "documents · reader")).toBe("Stories: keeps documents (stories, briefs), shown as a story reader.");
    expect(pageKindText("Plan", null)).toBe("Plan: a page the bot writes itself.");
    expect(pageKindText("Board", "list · board")).toBe("Board: keeps a list, shown as board.");
  });
});

describe("a bot's page style", () => {
  it("is read from what its page keeps, and only for a style the app offers", () => {
    expect(layoutOf("plan · plan")).toBe("plan");
    expect(layoutOf("list · checklist")).toBe("checklist");
    expect(layoutOf("list · board")).toBe("");
    expect(layoutOf(null)).toBe("");
    expect(layoutOf(undefined)).toBe("");
  });

  it("offers the six styles the home can show", () => {
    expect(PAGE_STYLES.map(([v]) => v)).toEqual(["checklist", "cards", "plan", "trail", "reader", "calendar"]);
  });
});
