// The phone app's first screen (app/dist/device.html) is plain script in a
// page, outside this build: a syntax error there stops the app on its logo.
// This compiles its script, so a broken one fails the tests.
import { describe, expect, it } from "vitest";
import html from "../../../../../app/dist/device.html?raw";

describe("the phone app's first screen", () => {
  it("has a script that compiles", () => {
    const scripts = [...html.matchAll(/<script(?:\s[^>]*)?>([\s\S]*?)<\/script>/g)].map((m) => m[1] ?? "");
    expect(scripts.length).toBeGreaterThan(0);
    for (const s of scripts) expect(() => new Function(s)).not.toThrow();
  });
});
