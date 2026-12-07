// Push notifications in the phone app: a tapped notification opens its
// bot's chat (and connects, so what it's about, like a card waiting for an
// OK, shows as it does on opening the app); and when to offer them.
import type { App } from "../app/context";
import { local } from "../state/store";

/** Opens `bot`'s chat for a tapped notification: at once if it's listed,
 *  else as soon as it is (the list comes from the copy or the home). */
export function openFromPush(app: Pick<App, "store" | "dispatch" | "wake">, bot: string): void {
  const s = app.store.getState();
  if (s.ui.dialog) app.dispatch(local("ui/close"));
  if (s.bots.byId[bot]) app.dispatch(local("ui/select", { bot }));
  else app.dispatch(local("ui/pendingSelect", { bot }));
  app.wake();
}

/** Kept once the person has answered the offer (either way): it's never
 *  shown again; Settings → Notifications still turns them on. */
export const PUSH_OFFERED = "oxbotPushOffered";

/** Whether to offer notifications now. */
export function offerDue(storage: Pick<Storage, "getItem"> | undefined): boolean {
  try {
    return storage?.getItem(PUSH_OFFERED) !== "1";
  } catch {
    return false;
  }
}

/** Said (on the window) when the notifications offer is answered: the
 *  camera-and-photos offer comes next. */
export const PUSH_ANSWERED = "oxbot:push-answered";

/** Kept once the camera-and-photos offer was answered (either way). */
export const MEDIA_OFFERED = "oxbotMediaOffered";

/** Whether to offer the camera and photos now: once, after notifications. */
export function mediaOfferDue(storage: Pick<Storage, "getItem"> | undefined): boolean {
  try {
    return storage?.getItem(PUSH_OFFERED) === "1" && storage?.getItem(MEDIA_OFFERED) !== "1";
  } catch {
    return false;
  }
}

export function mediaOfferAnswered(storage: Pick<Storage, "setItem"> | undefined): void {
  try {
    storage?.setItem(MEDIA_OFFERED, "1");
  } catch {
    // Storage blocked: it may be offered again next time.
  }
}

export function offerAnswered(storage: Pick<Storage, "setItem"> | undefined): void {
  try {
    storage?.setItem(PUSH_OFFERED, "1");
  } catch {
    // Storage blocked: it may be offered again next time.
  }
  globalThis.dispatchEvent?.(new Event(PUSH_ANSWERED));
}
