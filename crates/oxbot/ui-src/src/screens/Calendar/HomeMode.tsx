// How a Home view (Calendar, Meal Plan, Groceries, Records), or a bot's own
// page (a ready-made bot's Plan), and its bot's chat share the screen: the view alone (named for it: "Calendar", "Records",
// "Plan", "List"), the chat alone, or on a wide screen both side by side (Split).
// A phone has no Split: it shows the view instead. Shown in both headers,
// so either way back; the device remembers each view's choice. On the
// Family Planner (no AI) it's the view alone: the switch is shown but greyed,
// and Split or Chat says chats need Pro.
import { useEffect, useState } from "react";
import { useApp, useSel } from "../../app/context";
import { Segmented } from "../../components/ui";
import { local, type State } from "../../state/store";
import type { HomeMode as Mode } from "../../state/ui";
import { PREMIUM_CHAT, premiumNote } from "../Chat/actions";

const KEY = "oxbot.homeMode.";
/** Phone-sized: a Home view and its chat show one at a time. */
export const PHONE = "(max-width: 1024px)";

/** The page in effect: a bot with its own page shows it ("view") where
 *  another bot shows its chat. */
export function pageOf(s: State): State["ui"]["page"] {
  const bot = s.ui.current ? s.bots.byId[s.ui.current] : undefined;
  return s.ui.page === "chat" && bot?.view ? "view" : s.ui.page;
}

/** Whether the screen matches a media query, kept up to date. */
export function useMedia(query: string): boolean {
  const [on, setOn] = useState(() => matchMedia(query).matches);
  useEffect(() => {
    const m = matchMedia(query);
    const change = () => setOn(m.matches);
    change();
    m.addEventListener("change", change);
    return () => m.removeEventListener("change", change);
  }, [query]);
  return on;
}

/** Whether this is a phone-sized screen (no Split there). */
const useNarrow = () => useMedia(PHONE);

/** The open view's mode in effect: each view keeps its own (none yet:
 *  Split), and Split is the view alone on a phone. The view alone with no
 *  AI (the Family Planner). */
export function useHomeMode(): Mode {
  const mode = useSel((s) => s.ui.homeMode[pageOf(s)] ?? "split");
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const narrow = useNarrow();
  if (aiOff) return "full";
  return narrow && mode === "split" ? "full" : mode;
}

/** Each view's last choice on this device, once (none, or storage off: Split). */
export function useSavedHomeMode() {
  const { dispatch } = useApp();
  useEffect(() => {
    for (const page of ["calendar", "notes", "meals", "groceries", "view"]) {
      try {
        const m = localStorage.getItem(KEY + page);
        if (m === "split" || m === "full" || m === "chat") dispatch(local("ui/homeMode", { page, mode: m }));
      } catch {
        // Storage off: Split.
      }
    }
  }, [dispatch]);
}

export function HomeMode({ where, view }: { where: string; view: string }) {
  const app = useApp();
  const { dispatch } = app;
  const aiOff = useSel((s) => !!s.home.profile?.ai_off);
  const narrow = useNarrow();
  const mode = useHomeMode();
  const page = useSel(pageOf);
  const choose = (m: Mode) => {
    if (aiOff) {
      if (m !== "full") premiumNote(app, PREMIUM_CHAT);
      return;
    }
    dispatch(local("ui/homeMode", { page, mode: m }));
    try {
      localStorage.setItem(KEY + page, m);
    } catch {
      // Not kept on this device: fine.
    }
  };
  const options: (readonly [Mode, string])[] = [
    ...(narrow ? [] : [["split", "Split"] as const]),
    ["full", view],
    ["chat", "Chat"],
  ];
  // On a phone the switch floats near the bottom, in reach of a thumb
  // (Dec 12; localStorage oxbot.floatSwitch = 0 puts it back in the header).
  const floating = narrow && floatSwitch();
  return <Segmented className={`${aiOff ? "home-mode ai-off" : "home-mode"}${floating ? " home-mode-float" : ""}`} name={`homeMode-${where}`} label="Show" options={options} value={mode} onChange={choose} />;
}

/** Whether the switch floats on this device (unless turned off). */
function floatSwitch(): boolean {
  try {
    return localStorage.getItem("oxbot.floatSwitch") !== "0";
  } catch {
    return true;
  }
}
