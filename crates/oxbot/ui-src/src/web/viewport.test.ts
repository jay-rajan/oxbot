import { describe, expect, it, vi } from "vitest";
import { fitToVisible } from "./viewport";

// A stand-in window: a visual viewport, a document, scroll and timers.
function fakeWindow() {
  const handlers: Record<string, Array<() => void>> = {};
  const on = (name: string, fn: () => void) => {
    handlers[name] = [...(handlers[name] ?? []), fn];
  };
  const vv = { width: 400, height: 800, addEventListener: (n: string, fn: () => void) => on(`vv:${n}`, fn) };
  const style = new Map<string, string>();
  const classes = new Set<string>();
  const win = {
    visualViewport: vv,
    scrollX: 0,
    scrollY: 0,
    scrollTo: vi.fn((x: number, y: number) => {
      win.scrollX = x;
      win.scrollY = y;
    }),
    setTimeout: (fn: () => void, _ms: number) => {
      on("timer", fn);
      return 0;
    },
    addEventListener: (n: string, fn: () => void) => on(`win:${n}`, fn),
    document: {
      documentElement: {
        style: { setProperty: (k: string, v: string) => style.set(k, v) },
        classList: { toggle: (c: string, onOff: boolean) => (onOff ? classes.add(c) : classes.delete(c)) },
      },
      addEventListener: (n: string, fn: () => void) => on(`doc:${n}`, fn),
    },
  };
  const fire = (name: string) => {
    for (const fn of handlers[name] ?? []) fn();
  };
  const runTimers = () => {
    const due = handlers.timer ?? [];
    handlers.timer = [];
    for (const fn of due) fn();
  };
  return { win, vv, style, classes, fire, runTimers };
}

describe("the page fits what's visible on a phone", () => {
  it("a page scrolled by the keyboard goes back to the top", () => {
    const f = fakeWindow();
    fitToVisible(f.win as unknown as Window);
    f.win.scrollY = 240;
    f.fire("win:scroll");
    expect(f.win.scrollY).toBe(0);
  });

  it("closing the keyboard without a resize still fits the page again", () => {
    const f = fakeWindow();
    fitToVisible(f.win as unknown as Window);
    // The keyboard opens: the visible height shrinks.
    f.vv.height = 450;
    f.fire("vv:resize");
    expect(f.style.get("--app-h")).toBe("450px");
    expect(f.classes.has("kb-open")).toBe(true);
    // It closes with no resize event (iPhone): the field loses focus.
    f.vv.height = 800;
    f.win.scrollY = 120;
    f.fire("doc:focusout");
    f.runTimers();
    expect(f.style.get("--app-h")).toBe("800px");
    expect(f.classes.has("kb-open")).toBe(false);
    expect(f.win.scrollY).toBe(0);
  });
});
