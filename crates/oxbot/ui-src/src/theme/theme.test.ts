// Light or dark: the device's setting unless this device picked one.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { getTheme, initTheme, resolved, setTheme, THEME_KEY } from "./theme";

let deviceDark = false;
const kept = new Map<string, string>();
const html = { dataset: {} as Record<string, string> };

beforeEach(() => {
  kept.clear();
  deviceDark = false;
  html.dataset = {};
  vi.stubGlobal("document", { documentElement: html });
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => kept.set(k, v),
    removeItem: (k: string) => kept.delete(k),
  });
  vi.stubGlobal("matchMedia", () => ({ matches: deviceDark, addEventListener() {} }));
});

describe("theme", () => {
  it("follows the device until one is picked", () => {
    deviceDark = true;
    initTheme();
    expect(getTheme()).toBe("auto");
    expect(html.dataset.theme).toBe("dark");
    expect(resolved("auto")).toBe("dark");
  });

  it("keeps a picked theme on this device, whatever the device is set to", () => {
    deviceDark = true;
    setTheme("light");
    expect(kept.get(THEME_KEY)).toBe("light");
    expect(html.dataset.theme).toBe("light");
    initTheme();
    expect(html.dataset.theme).toBe("light");
    setTheme("auto");
    expect(kept.has(THEME_KEY)).toBe(false);
    expect(html.dataset.theme).toBe("dark");
  });
});
