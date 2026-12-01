import { describe, expect, it } from "vitest";
import { setWeekStart } from "../../state/calendar";
import { against, brokenPage, checkItems, monthOf, readPage, startDay, weekOf, words } from "./page";

describe("a bot's data page", () => {
  it("reads a layout, and leaves Markdown and half-written files alone", () => {
    expect(readPage('{"layout":"checklist","sections":[]}')?.layout).toBe("checklist");
    expect(readPage("# To-do\n- milk")).toBeNull();
    expect(readPage('{"layout":"poster"}')).toBeNull();
    expect(brokenPage('{"layout":"cards", "sec')).toBe(true);
    expect(brokenPage("# Plan")).toBe(false);
  });

  it("finds weeks and months from Sunday, or Monday if the home chose", () => {
    expect(weekOf("2026-12-03")).toEqual(["2026-11-29", "2026-11-30", "2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04", "2026-12-05"]);
    expect(monthOf("2026-11-28")[0]?.[0]).toBe("2026-11-01");
    setWeekStart("monday");
    expect(weekOf("2026-12-03")).toEqual(["2026-11-30", "2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04", "2026-12-05", "2026-12-06"]);
    const nov = monthOf("2026-11-28");
    expect(nov[0]?.slice(0, 7)).toEqual(Array(6).fill(null).concat(["2026-11-01"]));
    expect(nov.every((w) => w.length === 7)).toBe(true);
    setWeekStart("sunday");
  });

  it("opens on today, or the nearest day before it", () => {
    expect(startDay({ "2026-11-20": {}, "2026-11-27": {} }, "2026-11-28")).toBe("2026-11-27");
    expect(startDay({ "2026-12-01": {} }, "2026-11-28")).toBe("2026-12-01");
    expect(startDay(undefined, "2026-11-28")).toBe("2026-11-28");
  });

  it("colours a day against its target", () => {
    expect(against(1900, 2000)).toBe("under");
    expect(against(2300, 2000)).toBe("over");
    expect(against(undefined, 2000)).toBe("none");
  });

  it("reads a story's *slanted* words as well as its **words to sound out**", () => {
    expect(words("Last time: *Pip built a mount.* Sound out **creak**.")).toEqual([
      { text: "Last time: ", word: false },
      { text: "Pip built a mount.", word: false, em: true },
      { text: " Sound out ", word: false },
      { text: "creak", word: true },
      { text: ".", word: false },
    ]);
    // A lone star is just a star.
    expect(words("5 * 3")).toEqual([{ text: "5 * 3", word: false }]);
  });
  it("finds tick boxes anywhere and highlights words to sound out", () => {
    const p = readPage(JSON.stringify({ layout: "plan", days: { "2026-12-01": { items: [{ id: "a", title: "x", check: true }] } }, sections: [{ items: [{ title: "y" }] }] }));
    expect(checkItems(p!).map((i) => i.id)).toEqual(["a"]);
    expect(words("Pip held the **lantern** high")).toEqual([
      { text: "Pip held the ", word: false },
      { text: "lantern", word: true },
      { text: " high", word: false },
    ]);
  });
});
