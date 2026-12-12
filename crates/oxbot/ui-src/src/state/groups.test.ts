import { describe, expect, it } from "vitest";
import type { BotInfo } from "../net/protocol/BotInfo";
import { chosenGroups, groupBots, kindOf, startTemplates, templateKinds, withTemplateKinds } from "./groups";

const bot = (id: string, name: string, more: Partial<BotInfo> = {}): BotInfo =>
  ({ id, name, instructions: "", sharing: "everyone", members: [], created_by: "Jayadev Rajan", ...more }) as BotInfo;

describe("kindOf", () => {
  it("reads the name first, then the instructions", () => {
    expect(kindOf(bot("a", "Divit Homework Helper"))).toBe("School");
    expect(kindOf(bot("b", "Calorie Tracker Akhila"))).toBe("Health");
    expect(kindOf(bot("c", "Friday Family Movie Finder"))).toBe("Fun");
    expect(kindOf(bot("d", "Home Todo List"))).toBe("Home");
    expect(kindOf(bot("e", "AI News from X"))).toBe("Work");
    expect(kindOf(bot("f", "Helper", { instructions: "Plan the week's meals and a lunchbox for each day." }))).toBe("Home");
    expect(kindOf(bot("g", "Zed"))).toBe("Other");
  });
});

describe("groupBots", () => {
  const bots = [
    bot("movie", "Friday Family Movie Finder"),
    bot("ixl", "Divit IXL learning"),
    bot("cal-a", "Calorie Tracker Akhila"),
    bot("cal-j", "Calorie Tracker Jayadev"),
    bot("study", "Divit Study Planner"),
  ];
  it("by kind: in the kinds' order, empty ones left out", () => {
    const g = groupBots(bots);
    expect(g.map((x) => x.title)).toEqual(["School", "Health", "Fun"]);
    expect(g[1]?.ids).toEqual(["cal-a", "cal-j"]);
  });
  it("a bot made from a template goes where the template is", () => {
    const ready = [{ kind: "Health", added: [{ bot: "appt" }] }, { kind: "Learning", added: [{ bot: "ixl" }] }];
    const g = groupBots([bot("appt", "Appointment Finder"), bot("ixl", "Divit IXL learning")], templateKinds(ready));
    expect(g).toEqual([
      { title: "School", ids: ["ixl"] },
      { title: "Health", ids: ["appt"] },
    ]);
  });
  it("where the person moved a bot comes first, a section of their own after the kinds", () => {
    const ready = [{ kind: "Health", added: [{ bot: "appt" }] }];
    const chosen = chosenGroups(
      [
        { id: "s1", name: "Home" },
        { id: "s2", name: "Akhila's" },
      ],
      { appt: "s1", ixl: "s2", gone: "s9" },
    );
    expect(chosen).toEqual({ appt: "Home", ixl: "Akhila's" });
    const g = groupBots([bot("appt", "Appointment Finder"), bot("ixl", "Divit IXL learning"), bot("zed", "Zed")], templateKinds(ready), chosen);
    expect(g).toEqual([
      { title: "Home", ids: ["appt"] },
      { title: "Akhila's", ids: ["ixl"] },
      { title: "Other", ids: ["zed"] },
    ]);
  });
});

describe("startTemplates", () => {
  const t = (key: string, more: { manual?: boolean; added?: unknown[] } = {}) => ({ key, manual: false, added: [], ...more });
  const ready = [t("post-promoter"), t("trip-planner"), t("homework-helper"), t("calorie-tracker", { added: [{}] }), t("home-organizer", { manual: true })];
  it("school first for a family with a kid; never one already added", () => {
    expect(startTemplates(ready, { kids: true, aiOff: false }).map((x) => x.key)).toEqual(["homework-helper", "home-organizer", "trip-planner", "post-promoter"]);
    expect(startTemplates(ready, { kids: false, aiOff: false, most: 2 }).map((x) => x.key)).toEqual(["home-organizer", "trip-planner"]);
  });
  it("on the free plan, only templates that work without AI", () => {
    expect(startTemplates(ready, { kids: false, aiOff: true }).map((x) => x.key)).toEqual(["home-organizer"]);
  });
});

describe("withTemplateKinds", () => {
  it("adds an empty section for each kind the templates have, in order, own sections and Other after", () => {
    const groups = [
      { title: "Fun", ids: ["movies"] },
      { title: "Trips", ids: ["goa"] },
      { title: "Other", ids: ["misc"] },
    ];
    const ready = [{ kind: "School" }, { kind: "Fun" }, { kind: "Health" }];
    expect(withTemplateKinds(groups, ready).map((g) => [g.title, g.ids.length])).toEqual([
      ["School", 0],
      ["Health", 0],
      ["Fun", 1],
      ["Trips", 1],
      ["Other", 1],
    ]);
    expect(withTemplateKinds([], null).map((g) => g.title)).toEqual(["School", "Home", "Health", "Fun", "Work"]);
  });
});
