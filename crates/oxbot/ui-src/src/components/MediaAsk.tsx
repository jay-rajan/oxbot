// The camera and photos, asked once in advance on a phone (after the
// notifications offer, when the app has connected and the tour is done):
// so scanning a code, taking a photo or attaching a picture just works.
// "Allow" shows the phone's own questions ("while using the app").
import { useEffect, useState } from "react";
import { useApp, useSel } from "../app/context";
import { deviceBridge } from "../web/address";
import { PUSH_ANSWERED, mediaOfferAnswered, mediaOfferDue } from "../web/push";
import { Banner, Button } from "./ui";
import "./pushAsk.css";

/** How long after connecting (or the notifications answer) before it's offered. */
const SETTLE_MS = 2500;

export function MediaAsk() {
  const app = useApp();
  const connected = useSel((s) => s.connection.status === "open");
  const dialog = useSel((s) => s.ui.dialog);
  const [due, setDue] = useState(false);
  // Offered once the notifications offer is answered (now, or before).
  const [pushAnswered, setPushAnswered] = useState(0);
  useEffect(() => {
    const answered = () => setPushAnswered((n) => n + 1);
    globalThis.addEventListener(PUSH_ANSWERED, answered);
    return () => globalThis.removeEventListener(PUSH_ANSWERED, answered);
  }, []);
  useEffect(() => {
    void pushAnswered;
    const media = deviceBridge(window)?.media;
    if (!media || !connected || due || !mediaOfferDue(globalThis.localStorage)) return;
    let live = true;
    const timer = setTimeout(() => {
      media
        .state()
        .then((s) => live && setDue(s.camera === "prompt" || s.photos === "prompt"))
        .catch(() => {});
    }, SETTLE_MS);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [connected, pushAnswered, due]);

  if (!due || dialog) return null;
  const answer = (allow: boolean) => {
    mediaOfferAnswered(globalThis.localStorage);
    setDue(false);
    if (!allow) return;
    deviceBridge(window)
      ?.media?.ask()
      .then((m) => {
        if (m.camera === "denied" || m.photos === "denied") {
          app.toast("Some access is off. You can turn it on in the phone's Settings for Oxbot.");
        }
      })
      .catch((e) => app.toast(String(e), true));
  };
  return (
    <Banner
      id="mediaOffer"
      className="push-offer"
      role="dialog"
      actions={
        <>
          <Button size="sm" kind="quiet" id="mediaOfferLater" onClick={() => answer(false)}>
            Not now
          </Button>
          <Button size="sm" kind="primary" id="mediaOfferOn" onClick={() => answer(true)}>
            Allow
          </Button>
        </>
      }
    >
      Allow the camera and photos, to scan codes, take photos and attach pictures for your bots?
    </Banner>
  );
}
