import { describe, expect, it } from "vitest";
import { pageKindText } from "./BotSettingsDialog";

describe("what a bot's page is", () => {
  it("says what it keeps and how it shows it, in plain words", () => {
    expect(pageKindText("Stories", "documents · reader")).toBe("Stories: keeps documents (stories, briefs), shown as a story reader.");
    expect(pageKindText("Plan", null)).toBe("Plan: a page the bot writes itself.");
    expect(pageKindText("Board", "list · board")).toBe("Board: keeps a list, shown as board.");
  });
});
