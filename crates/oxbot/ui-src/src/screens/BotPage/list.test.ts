import { describe, expect, it } from "vitest";
import { isListLayout, listGlance, listModel } from "./list";
import { claims, divitStudy, mathStudy, movies, roadMap, TODAY, todo } from "./list.fixtures";
import { readPage } from "./page";

const titles = (m: ReturnType<typeof listModel>, tab = 0, group = 0) => m.tabs[tab]?.groups[group]?.buckets.map((b) => b.title);
const ids = (m: ReturnType<typeof listModel>, tab = 0, group = 0) => m.tabs[tab]?.groups[group]?.buckets.map((b) => b.rows.map((r) => r.item.id));

describe("the List page", () => {
  it("draws checklist, cards and plan alike, and leaves trips, trackers and readers alone", () => {
    for (const l of ["checklist", "cards", "plan", "list"]) expect(isListLayout(l)).toBe(true);
    for (const l of ["trail", "calendar", "reader"]) expect(isListLayout(l)).toBe(false);
    expect(readPage('{"layout":"list","sections":[]}')?.layout).toBe("list");
  });

  it("merges a study plan's dates into one to-do list under date headings, done ones apart", () => {
    const m = listModel(mathStudy, TODAY);
    expect(m.tabs.map((t) => t.label)).toEqual(["Plan", "Resources"]);
    expect(m.tabs[0]?.groups).toHaveLength(1);
    expect(titles(m)).toEqual(["Overdue", "Today", "Tomorrow", "Mon, Dec 14", "Next week", "January 2027"]);
    expect(ids(m)).toEqual([["s2"], ["s3"], ["s4"], ["s5"], ["s6"], ["s7"]]);
    const buckets = m.tabs[0]?.groups[0]?.buckets ?? [];
    expect(buckets[0]?.late).toBe(true);
    // A day's heading says the day; the row says its time. A heading for
    // several days has each row say its date.
    expect(buckets[1]?.dated).toBe(false);
    expect(buckets[1]?.rows[0]?.clock).toBe("4:00 PM");
    expect(buckets[4]?.dated).toBe(true);
    expect(m.tabs[0]?.groups[0]?.done.map((r) => r.item.id)).toEqual(["s1"]);
    expect(m.progress).toEqual({ done: 1, total: 7 });
    // Added by hand on the plan: today; on its list: that list.
    expect(m.tabs[0]?.where).toEqual({ day: TODAY, label: "today" });
    expect(m.tabs[1]?.where).toEqual({ tab: 0, label: "Resources" });
    expect(m.tabs[1]?.groups[0]?.buckets[0]?.rows).toHaveLength(2);
  });

  it("files claims as to-dos by date, undated last", () => {
    const m = listModel(claims, TODAY);
    expect(m.tabs.map((t) => t.label)).toEqual(["List"]);
    expect(titles(m)).toEqual(["Overdue", "Today", "Thu, Dec 17", "Undated"]);
    expect(ids(m)).toEqual([["c1"], ["c2"], ["c3"], ["c5"]]);
    expect(m.tabs[0]?.groups[0]?.buckets[2]?.rows[0]?.clock).toBe("9:00 AM");
    expect(m.tabs[0]?.groups[0]?.done.map((r) => r.item.id)).toEqual(["c4"]);
    expect(m.tabs[0]?.where).toEqual({});
  });

  it("shows films with pictures as big cards, each list a group", () => {
    const m = listModel(movies, TODAY);
    const groups = m.tabs[0]?.groups ?? [];
    expect(groups.map((g) => [g.title, g.cards])).toEqual([
      ["To watch", true],
      ["Watched", true],
      ["Passed", false],
    ]);
    // No dates: one list, in the bot's order; what's watched folded away.
    expect(groups[0]?.buckets.map((b) => [b.title, b.rows.length])).toEqual([[undefined, 3]]);
    expect(groups[1]?.buckets).toEqual([]);
    expect(groups[1]?.done).toHaveLength(1);
    expect(m.tickable).toBe(true);
  });

  it("keeps a plain to-do list plain: no headings, and progress", () => {
    const m = listModel(todo, TODAY);
    expect(m.tabs).toHaveLength(1);
    expect(titles(m)).toEqual([undefined]);
    expect(ids(m)).toEqual([["t1", "t3"]]);
    expect(m.progress).toEqual({ done: 1, total: 3 });
    // An older page with no progress of its own: counted from its tick boxes.
    const { progress: _, ...bare } = todo;
    expect(listModel(bare, TODAY).progress).toEqual({ done: 1, total: 3 });
  });

  it("keeps a plan's named weeks as lists of their own", () => {
    const m = listModel(divitStudy, TODAY);
    expect(m.tabs.map((t) => t.label)).toEqual(["Plan"]);
    expect(m.tabs[0]?.groups.map((g) => g.title)).toEqual(["Week 1", "Week 2"]);
    expect(m.tabs[0]?.where).toEqual({});
  });

  it("puts tabs only where the home gives several lists", () => {
    const cards = listModel({ layout: "cards", tabs: [{ label: "Open", sections: [{ items: [{ title: "a" }] }] }, { label: "Closed", sections: [{ items: [{ title: "b" }] }] }] }, TODAY);
    expect(cards.tabs.map((t) => [t.label, t.where.tab])).toEqual([
      ["Open", 0],
      ["Closed", 1],
    ]);
    expect(cards.tickable).toBe(false);
  });

  it("glances the same way at every list: progress and the next to-do, the next date, or a count", () => {
    expect(listGlance(mathStudy, TODAY)).toEqual({ bar: { done: 1, total: 7 }, big: "1 of 7 done", line: "Thu, Dec 10 · Geometry: angles" });
    expect(listGlance(roadMap, TODAY)).toEqual({ bar: { done: 2, total: 5 }, big: "2 of 5 done", line: "Today · One List page in the app" });
    expect(listGlance(todo, TODAY)?.line).toBe("Book the dentist");
    const allDone = { ...todo, progress: { label: "Done", done: 3, total: 3 } };
    expect(listGlance(allDone, TODAY)?.big).toBe("All done");
    const events = { layout: "cards" as const, sections: [{ items: [{ title: "Recital", due: "2026-12-14" }, { title: "Bake sale", due: "2026-12-01" }] }] };
    expect(listGlance(events, TODAY)).toEqual({ big: "Mon, Dec 14", line: "Recital" });
    expect(listGlance({ layout: "cards", sections: [{ items: [{ title: "A" }, { title: "B" }] }] }, TODAY)).toEqual({ big: "2 items", line: "A" });
    expect(listGlance({ layout: "cards" }, TODAY)).toBeNull();
  });
});
