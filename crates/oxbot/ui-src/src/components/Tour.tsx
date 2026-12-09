// The tour: shown once after a phone pairs with a family (the first screen
// marks it due: TOUR_DUE), and again from Settings → General ("Show the
// tour"). Each step points at the real thing on screen, with Back, Next and
// Skip: on a phone, its home screen of tiles (PHONE_STEPS); wider, the
// sidebar (STEPS).
import { useCallback, useEffect, useLayoutEffect, useState } from "react";
import { useApp, useSel } from "../app/context";
import { local } from "../state/store";
import "./tour.css";

/** Set by the phone's first screen when a pairing is made. */
export const TOUR_DUE = "oxbotTourDue";
/** Asks for the tour again (Settings). */
export const TOUR_EVENT = "oxbot:tour";
/** Said when the tour closes (finished or skipped). */
export const TOUR_CLOSED = "oxbot:tourClosed";

export interface Step {
  title: string;
  text: string;
  /** What it points at (a CSS selector); none: a card in the middle. */
  target?: string;
  /** The sidebar open (true) or closed (false) for it, on a phone. */
  side?: boolean;
  /** A page to show for it. */
  page?: "calendar";
  /** Where it points instead on a phone-sized screen (the tab bar's there). */
  phone?: { target: string; side: boolean };
}

/** A phone-sized screen: the tab bar shows and the sidebar has only bots (shell.css). */
const PHONE = "(max-width: 1024px)";

export const STEPS: Step[] = [
  {
    title: "Welcome to Oxbot Family",
    text: "Your family's own home computer, kept in sync on everyone's phone. A quick look around? It takes half a minute.",
  },
  {
    title: "Your family's home",
    text: "Calendar, Meal Plan, Groceries and Records, shared with the whole family.",
    target: "#side .side-home",
    side: true,
    phone: { target: ".phone-tabs", side: false },
  },
  {
    title: "Explore bots",
    text: "Ready-made bots for trips, study plans, meals and more. Add one in a tap, then make it your family's own.",
    target: "#exploreBtn",
    side: true,
  },
  {
    title: "The page and the chat",
    text: "Pages have this switch: the page, the chat, or both side by side. On a bot's page, the bar at the bottom adds to it.",
    target: ".app.home .cal-head .home-mode",
    side: false,
    page: "calendar",
  },
  {
    title: "People, websites and settings",
    text: "Add the family under People: each person joins by scanning a code from this phone. Settings has your profile, usage, your plan and this tour again (under General).",
    target: "#side .side-foot",
    side: true,
  },
];

/** A phone's (or tablet's) tour: the home screen of tiles (Dashboard),
 *  which stays open throughout. A selector that matches several things
 *  (the four Home tiles) is pointed at as one. */
export const PHONE_STEPS: Step[] = [
  {
    title: "Welcome to Oxbot Family",
    text: "Your family's own home computer, kept in sync on everyone's phone. A quick look around? It takes half a minute.",
  },
  {
    title: "Your family's home",
    text: "Calendar, Meal Plan, Groceries and Records, shared with the whole family. Each shows today at a glance: the next event, the next meal, what to buy.",
    target: ".tiles .tile.home",
    side: true,
  },
  {
    title: "Your bots",
    text: "Each bot's tile shows what it keeps: a tracker's day, a plan's progress, its latest reply. Tap one to open its page; Chat is at the top, and ‹ brings you back here. Long-press to pin it to the top.",
    target: ".tiles .tile:not(.home):not(.explore)",
    side: true,
  },
  {
    title: "Explore bots",
    text: "Ready-made bots for trips, study plans, meals and more. Add one in a tap, then make it your family's own.",
    target: "#exploreTile",
    side: true,
  },
  {
    title: "Make your own",
    text: "Say what a new bot should do, in your own words, and it's ready.",
    target: "#newBot",
    side: true,
  },
  {
    title: "You and settings",
    text: "Your initial opens Settings: the family and its people, your plan and usage, the theme, and this tour again (under General).",
    target: ".dash-me",
    side: true,
  },
];

/** Whether the tour is due (a pairing was just made), and it's then not. */
export function takeTourDue(storage: Pick<Storage, "getItem" | "removeItem"> | undefined): boolean {
  try {
    if (storage?.getItem(TOUR_DUE) !== "1") return false;
    storage.removeItem(TOUR_DUE);
    return true;
  } catch {
    return false;
  }
}

interface Box {
  top: number;
  left: number;
  width: number;
  height: number;
}

export function Tour() {
  const { dispatch } = useApp();
  const connected = useSel((s) => s.connection.status === "open");
  const [open, setOpen] = useState(false);
  const [at, setAt] = useState(0);
  const [box, setBox] = useState<Box | null>(null);

  // Due after a pairing (once connected, so the screen is there), or asked for.
  useEffect(() => {
    if (connected && takeTourDue(globalThis.localStorage)) {
      setAt(0);
      setOpen(true);
    }
  }, [connected]);
  useEffect(() => {
    const ask = () => {
      setAt(0);
      setOpen(true);
    };
    globalThis.addEventListener(TOUR_EVENT, ask);
    return () => globalThis.removeEventListener(TOUR_EVENT, ask);
  }, []);

  // A phone's tour is of its home screen of tiles; a wider screen's of the sidebar.
  const steps = globalThis.matchMedia?.(PHONE).matches ? PHONE_STEPS : STEPS;
  const step = steps[at];
  const close = useCallback(() => {
    setOpen(false);
    setBox(null);
    // A phone stays on its tiles; a wider screen closes the sidebar it opened.
    dispatch(local("ui/side", { open: !!globalThis.matchMedia?.(PHONE).matches }));
    globalThis.dispatchEvent(new Event(TOUR_CLOSED));
  }, [dispatch]);

  // Set the screen up for the step, then find what it points at (a step
  // with nothing to point at, like the bar with no bot page open, is passed).
  useLayoutEffect(() => {
    if (!open || !step) return;
    if (step.page) dispatch(local("ui/page", { page: step.page }));
    const phone = step.phone && globalThis.matchMedia?.(PHONE).matches ? step.phone : null;
    const side = phone ? phone.side : step.side;
    const target = phone ? phone.target : step.target;
    if (side !== undefined) dispatch(local("ui/side", { open: side }));
    let tries = 0;
    let timer: ReturnType<typeof setTimeout>;
    const find = () => {
      if (!target) {
        setBox(null);
        return;
      }
      // Several matches (the four Home tiles) are pointed at as one; a
      // "first of a kind" selector takes just its first.
      const all = [...document.querySelectorAll<HTMLElement>(target)].filter((e) => e.offsetParent);
      const els = target.includes(":not(") ? all.slice(0, 1) : all;
      if (els.length) {
        els[0]?.scrollIntoView({ block: "nearest" });
        const rects = els.map((e) => e.getBoundingClientRect()).filter((r) => r.width > 0 && r.height > 0);
        if (rects.length) {
          const top = Math.min(...rects.map((r) => r.top));
          const left = Math.min(...rects.map((r) => r.left));
          const bottom = Math.max(...rects.map((r) => r.bottom));
          const right = Math.max(...rects.map((r) => r.right));
          const pad = 6;
          setBox({ top: top - pad, left: left - pad, width: right - left + pad * 2, height: bottom - top + pad * 2 });
          return;
        }
      }
      // The sidebar may still be sliding in: look again, then pass the step.
      if (++tries < 8) timer = setTimeout(find, 60);
      else setAt((n) => Math.min(n + 1, steps.length - 1));
    };
    timer = setTimeout(find, 80);
    const again = () => find();
    globalThis.addEventListener("resize", again);
    return () => {
      clearTimeout(timer);
      globalThis.removeEventListener("resize", again);
    };
  }, [open, step, steps.length, dispatch]);

  if (!open || !step) return null;
  const last = at === steps.length - 1;
  // The card sits below what's pointed at, or above it near the bottom.
  const below = box ? box.top + box.height + 220 < globalThis.innerHeight : false;
  const cardStyle = box
    ? below
      ? { top: box.top + box.height + 12 }
      : { bottom: globalThis.innerHeight - box.top + 12 }
    : undefined;
  return (
    <div className="tour" role="dialog" aria-modal="true" aria-labelledby="tourTitle">
      {box ? (
        <div className="tour-hole" style={{ top: box.top, left: box.left, width: box.width, height: box.height }} />
      ) : (
        <div className="tour-dim" />
      )}
      <div className={box ? "tour-card" : "tour-card middle"} style={cardStyle}>
        <div className="tour-count">
          {at + 1} of {steps.length}
        </div>
        <h2 id="tourTitle">{step.title}</h2>
        <p>{step.text}</p>
        <div className="tour-buttons">
          {last ? null : (
            <button type="button" className="tour-skip" id="tourSkip" onClick={close}>
              {at === 0 ? "Skip the tour" : "Skip"}
            </button>
          )}
          <span className="tour-grow" />
          {at > 0 ? (
            <button type="button" className="tour-back" onClick={() => setAt(at - 1)}>
              Back
            </button>
          ) : null}
          <button type="button" className="tour-next" id="tourNext" onClick={() => (last ? close() : setAt(at + 1))}>
            {last ? "Done" : at === 0 ? "Show me around" : "Next"}
          </button>
        </div>
      </div>
    </div>
  );
}
