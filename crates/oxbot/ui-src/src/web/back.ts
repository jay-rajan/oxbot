// The phone's Back (Android's back swipe) goes back in the page's history,
// and with nowhere to go back to it leaves the app. So each open window
// (a dialog, the bot drawer) adds a history entry, and going back closes
// the top one instead. In a browser, its Back button does the same.
import { useEffect, useRef } from "react";

type Layer = { close: () => void; who: string };

const open: Layer[] = [];
/** Back steps the page took itself (a window closed by its own button). */
let ours = 0;
/** Entries of windows the page closed itself, not yet stepped back over:
 *  a window opened in the same moment takes one over instead (the drawer
 *  closing as Settings opens from it). Stepping back then would land after
 *  the new window's entry and take that instead, leaving Back nothing to
 *  close but the app. */
let spare = 0;

function stepBack() {
  while (spare > 0) {
    spare -= 1;
    ours += 1;
    history.back();
  }
}

function onPop() {
  if (ours > 0) {
    ours -= 1;
    return;
  }
  open.pop()?.close();
}

let listening = false;

/** Adds a window that Back closes (calling `close`). Returns what to call
 *  when the page closes it itself, which takes its history entry back out. */
export function addLayer(close: () => void, who = ""): () => void {
  if (!listening) {
    window.addEventListener("popstate", onPop);
    listening = true;
  }
  const layer = { close, who };
  open.push(layer);
  if (spare > 0) spare -= 1;
  else history.pushState(history.state, "");
  return () => {
    const i = open.indexOf(layer);
    // Back closed it already: its entry is gone.
    if (i < 0) return;
    open.splice(i, 1);
    spare += 1;
    setTimeout(stepBack, 0);
  };
}

/** While `isOpen`, Back calls `close` instead of leaving the page. */
export function useBackCloses(isOpen: boolean, close: () => void, who = "") {
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => {
    if (!isOpen) return;
    return addLayer(() => latest.current(), who);
  }, [isOpen, who]);
}

/** The Android app's Back (MainActivity.kt) asks here first: the top
 *  window closes and it says so (true), or nothing's open (false) and the app
 *  leaves. Its history entry stays behind, unused: Android's Back no longer
 *  walks the page's history, which skips entries a tap didn't add. */
export function nativeBack(): boolean {
  const layer = open.pop();
  if (!layer) return false;
  layer.close();
  return true;
}
if (typeof window !== "undefined") {
  const w = window as unknown as { oxbotBack?: () => boolean; oxbotLayers?: () => string[] };
  w.oxbotBack = nativeBack;
  // What Back would close, top last (for checking on a device).
  w.oxbotLayers = () => open.map((l) => l.who || "?");
}

/** For tests: forgets every window. */
export function resetLayers() {
  open.length = 0;
  ours = 0;
  spare = 0;
}
