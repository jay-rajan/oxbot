import { describe, expect, it } from "vitest";
import type { SetupReport } from "../../net/protocol";
import {
  botShares,
  bytes,
  doorHere,
  fixParts,
  missingChecks,
  money,
  setupReady,
  siteRows,
  swappedText,
  tokens,
  usageText,
} from "./format";
import { machineKind } from "./PeopleTab";

describe("format", () => {
  it("a bot's AI use: requests, size and cache share", () => {
    expect(tokens(950)).toBe("950");
    expect(tokens(113_237)).toBe("113k");
    expect(tokens(1_400_000)).toBe("1.4M");
    expect(usageText({ requests: 241, prompt_tokens: 27_290_000, cached_tokens: 25_925_500 })).toBe(
      "241 requests · about 113k tokens each · 95% from cache",
    );
    expect(usageText({ requests: 0, prompt_tokens: 0, cached_tokens: 0 })).toBe(
      "0 requests · about 0 tokens each · 0% from cache",
    );
  });

  it("bots compared with the busiest", () => {
    const paid = botShares([
      { bot: "a", cost_usd: 1, requests: 90 },
      { bot: "b", cost_usd: 4, requests: 10 },
      { bot: "c", cost_usd: 0, requests: 0 },
    ]);
    expect(paid.byCost).toBe(true);
    expect(paid.rows.map((r) => [r.bot, r.share])).toEqual([["b", 100], ["a", 25]]);
    const free = botShares([{ bot: "a", cost_usd: 0, requests: 5 }, { bot: "b", cost_usd: 0, requests: 20 }]);
    expect(free.byCost).toBe(false);
    expect(free.rows.map((r) => r.share)).toEqual([100, 25]);
    expect(botShares([]).rows).toEqual([]);
  });

  it("money and bytes", () => {
    expect(money(0)).toBe("$0.00");
    expect(money(0.004)).toBe("<$0.01");
    expect(money(1.5)).toBe("$1.50");
    expect(bytes(0)).toBe("0 B");
    expect(bytes(500)).toBe("500 B");
    expect(bytes(2048)).toBe("2.0 KB");
    expect(bytes(20480)).toBe("20 KB");
    expect(bytes(3 * 1024 * 1024)).toBe("3.0 MB");
  });

  it("swapped details in words", () => {
    expect(swappedText({})).toBe("");
    expect(swappedText({ email: 2, person: 1, phone: 0 })).toBe("swapped out: 2 emails, 1 name");
    expect(swappedText({ thing: 3 })).toBe("swapped out: 3 things");
  });

  it("setup: ready, and what to list", () => {
    const setup: SetupReport = {
      checks: [
        { id: "chrome", name: "Chrome", ok: true, detail: "found", fix: null, optional: false },
        { id: "mic", name: "Dictation", ok: false, detail: "No microphone", fix: null, optional: true },
      ],
    };
    expect(setupReady(null)).toBe(true);
    expect(setupReady(setup)).toBe(true);
    expect(missingChecks(setup, false)).toEqual([]);
    expect(missingChecks(setup, true).map((c) => c.id)).toEqual(["mic"]);
    const broken = { checks: [...setup.checks, { id: "node", name: "Node", ok: false, detail: "missing", fix: null, optional: false }] };
    expect(setupReady(broken)).toBe(false);
  });

  it("commands in a fix are code", () => {
    expect(fixParts("Run  brew install node  then retry")).toEqual([
      { text: "Run", code: false },
      { text: "brew install node", code: true },
      { text: "then retry", code: false },
    ]);
  });

  it("site rows: home first, fine-grained-only sites, then private ones not at home", () => {
    const s = (site: string) => ({ site, signed_in_ms: 1, icon: null });
    const rows = siteRows([s("a.com")], [s("a.com"), s("b.com"), s("c.com")], ["c.com", "a.com"]);
    expect(rows.map((r) => `${r.site.site}:${r.mine ? "mine" : r.stepOnly ? "step" : "home"}`)).toEqual([
      "a.com:home",
      "c.com:step",
      "b.com:mine",
      "c.com:mine",
    ]);
  });

  it("the door: here and listed", () => {
    const net = { id: "x", label: "Home", here: true };
    expect(doorHere(null)).toEqual({ here: null, listed: false });
    expect(doorHere({ open: true, why: "", networks: [], current: net, name: "" }).listed).toBe(false);
    expect(doorHere({ open: true, why: "", networks: [net], current: net, name: "" }).listed).toBe(true);
  });
});

describe("the machine that runs the bots", () => {
  it("is a personal laptop or computer, by its name", () => {
    expect(machineKind("Jayadev’s MacBook Pro")).toBe("Personal laptop");
    expect(machineKind("Jay's Mac mini")).toBe("Personal computer");
    expect(machineKind(null)).toBe("Personal computer");
  });
});
