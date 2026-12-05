// The offer of notifications, on a phone paired with a family's cloud home:
// once, after pairing, when the app has connected and the tour (if any) is
// done, never before. "Turn on" shows the phone's own question; either
// answer is kept, and Settings → Notifications can turn them on later.
import { useEffect, useState } from "react";
import { useApp, useSel } from "../app/context";
import { deviceBridge } from "../web/address";
import { offerAnswered, offerDue } from "../web/push";
import { TOUR_CLOSED, TOUR_DUE } from "./Tour";
import { Banner, Button } from "./ui";
import "./pushAsk.css";

/** How long after connecting before it's offered: the screen settles first. */
const SETTLE_MS = 2500;

export function PushAsk() {
  const app = useApp();
  const connected = useSel((s) => s.connection.status === "open");
  const dialog = useSel((s) => s.ui.dialog);
  const [due, setDue] = useState(false);
  // A tour about to show (a pairing was just made): offered after it.
  const [tourDone, setTourDone] = useState(() => {
    try {
      return globalThis.localStorage?.getItem(TOUR_DUE) !== "1";
    } catch {
      return true;
    }
  });
  useEffect(() => {
    const done = () => setTourDone(true);
    globalThis.addEventListener(TOUR_CLOSED, done);
    return () => globalThis.removeEventListener(TOUR_CLOSED, done);
  }, []);
  useEffect(() => {
    const push = deviceBridge(window)?.push;
    if (!push || !connected || !offerDue(globalThis.localStorage)) return;
    let live = true;
    const timer = setTimeout(() => {
      push
        .state()
        .then((s) => live && setDue(s.cloud && s.permission === "prompt"))
        .catch(() => {});
    }, SETTLE_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [connected]);

  if (!due || !tourDone || dialog) return null;
  const answer = (turnOn: boolean) => {
    offerAnswered(globalThis.localStorage);
    setDue(false);
    if (!turnOn) return;
    deviceBridge(window)
      ?.push?.ask()
      .then((p) => {
        if (p === "granted") app.toast("Notifications are on. Change them in Settings → Notifications.");
      })
      .catch((e) => app.toast(String(e), true));
  };
  return (
    <Banner
      id="pushOffer"
      className="push-offer"
      role="dialog"
      actions={
        <>
          <Button size="sm" kind="quiet" id="pushOfferLater" onClick={() => answer(false)}>
            Not now
          </Button>
          <Button size="sm" kind="primary" id="pushOfferOn" onClick={() => answer(true)}>
            Turn on
          </Button>
        </>
      }
    >
      Get a notification when a scheduled run is done, or a bot needs your OK or a sign-in?
    </Banner>
  );
}
