import { describe, expect, it } from "vitest";
import { local } from "./store";
import { initialUi, uiReducer } from "./ui";

describe("picking a bot on a phone", () => {
  const onTiles = { ...initialUi, sideOpen: true };
  it("a tap opens it, leaving the tiles", () => {
    expect(uiReducer(onTiles, local("ui/select", { bot: "home-calendar" })).sideOpen).toBe(false);
  });
  it("the app's own pick (the list came, the open bot was deleted) stays on the tiles", () => {
    const s = uiReducer(onTiles, local("ui/select", { bot: "home-calendar", quiet: true }));
    expect(s.current).toBe("home-calendar");
    expect(s.sideOpen).toBe(true);
    expect(uiReducer(onTiles, local("ui/page", { page: "calendar", quiet: true })).sideOpen).toBe(true);
  });
});
