// The phone's microphone, for talking instead of typing (a phone app from
// 1.0.6 on). The first tap asks the phone's question; after that a tap
// listens and the words go into the box where the cursor was, as they're
// heard. Only ever while the app is open and in front: it stops when the
// app leaves the screen. Speech becomes words on the phone itself.
import { useCallback, useEffect, useRef, useState } from "react";
import type { App } from "../../app/context";
import { deviceBridge, type SpeechBridge } from "../../web/address";

/** The microphone's picture (both microphones' buttons). */
export function MicIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round">
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5.5 11a6.5 6.5 0 0 0 13 0M12 17.5V21" />
    </svg>
  );
}

/** While listening: a square, to stop (the button is a red circle then). */
export function StopIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor" />
    </svg>
  );
}

/** Cancel while listening (at the box's left, where Attach is). */
export function CancelIcon() {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
      <path d="M7 7l10 10M17 7 7 17" />
    </svg>
  );
}

/** What a tap says when the microphone can't be used. */
export const MIC_DENIED = "The microphone is off for Oxbot. Turn it on in the phone's Settings → Oxbot, then tap it again.";
export const MIC_UNAVAILABLE = "Talking instead of typing isn't available on this phone.";

/** The words, put between what was before and after the cursor. */
export function withWords(before: string, words: string, after: string): string {
  const lead = before && words && !/\s$/.test(before) ? `${before} ` : before;
  const tail = after && words && !/^\s/.test(after) ? ` ${after}` : after;
  return `${lead}${words}${tail}`;
}

type Box = HTMLInputElement | HTMLTextAreaElement | null;

/** Keeps the newest words in sight as they come in: a one-line box
 *  doesn't scroll by itself when its text is set, so a long sentence ran
 *  on out of view, under the buttons. */
function followWords(el: Box): void {
  requestAnimationFrame(() => {
    if (!el) return;
    if (el instanceof HTMLTextAreaElement) el.scrollTop = el.scrollHeight;
    else el.scrollLeft = el.scrollWidth;
  });
}

/** The microphone for a box whose text is `value` (`set` changes it). */
export function usePhoneMic(app: Pick<App, "toast">, value: string, set: (text: string) => void, box: () => Box) {
  const speech: SpeechBridge | undefined = deviceBridge(window)?.speech;
  const [listening, setListening] = useState(false);
  const [usable, setUsable] = useState(!!speech);
  const latest = useRef({ value, set });
  /** Whether it's listening (until a tap, sending, or leaving the app). */
  const on = useRef(false);
  latest.current = { value, set };

  useEffect(() => {
    speech?.state().then((s) => setUsable(s !== "unavailable"), () => setUsable(false));
  }, [speech]);

  // Leaving the screen stops it (the phone stops it too).
  useEffect(() => {
    if (!listening || !speech) return;
    const hide = () => {
      if (!document.hidden) return;
      on.current = false;
      setListening(false);
      void speech.stop();
    };
    document.addEventListener("visibilitychange", hide);
    return () => document.removeEventListener("visibilitychange", hide);
  }, [listening, speech]);

  // A tap listens until the person taps it again (or sends, or leaves the
  // app), through pauses: what was said so far is kept.
  const toggle = useCallback(async () => {
    if (!speech) return;
    if (on.current) {
      on.current = false;
      setListening(false);
      await speech.stop().catch(() => {});
      return;
    }
    let state = await speech.state().catch(() => "unavailable" as const);
    if (state === "prompt") state = await speech.ask().catch(() => "denied" as const);
    if (state === "denied") return app.toast(MIC_DENIED);
    if (state !== "granted") return app.toast(MIC_UNAVAILABLE);
    const el = box();
    const text = latest.current.value;
    const at = el?.selectionStart ?? text.length;
    const to = el?.selectionEnd ?? text.length;
    const before = text.slice(0, at);
    const after = text.slice(to);
    let said = "";
    on.current = true;
    setListening(true);
    // A recognizer that keeps ending at once with nothing heard isn't
    // listened to again for ever: three in a row and it stops.
    let empty = 0;
    let rounds = 0;
    const round = async (): Promise<void> => {
      let heard = "";
      const began = Date.now();
      const again = rounds > 0;
      rounds += 1;
      await new Promise<void>((done, fail) => {
        speech
          .listen((h) => {
            if ((h.event === "partial" || h.event === "final") && h.text !== undefined) {
              heard = h.text;
              if (on.current) {
                latest.current.set(withWords(before, withWords(said, heard, ""), after));
                followWords(box());
              }
            } else if (h.event === "end") {
              done();
            }
          }, undefined, again)
          .catch(fail);
      });
      said = withWords(said, heard, "");
      empty = !heard && Date.now() - began < 2000 ? empty + 1 : 0;
      if (empty >= 3) throw new Error("The microphone stopped: the phone's speech recognition isn't answering. Try again in a moment.");
      // The phone's recognizer stopped by itself (a pause): listen on, as the
      // ChatGPT and Claude apps do, until the person taps it off.
      if (on.current && !document.hidden) return round();
    };
    try {
      await round();
    } catch (err) {
      app.toast(String((err as Error)?.message ?? err) || MIC_UNAVAILABLE);
    } finally {
      on.current = false;
      setListening(false);
      box()?.focus();
    }
  }, [speech, app, box]);

  /** Cancel: stops it and clears the box. */
  const cancel = useCallback(() => {
    if (!on.current || !speech) return;
    on.current = false;
    setListening(false);
    void speech.stop().catch(() => {});
    latest.current.set("");
  }, [speech]);

  /** Sending stops it. */
  const stop = useCallback(() => {
    if (!on.current || !speech) return;
    on.current = false;
    setListening(false);
    void speech.stop().catch(() => {});
  }, [speech]);

  return { usable: !!speech && usable, listening, toggle, stop, cancel };
}
